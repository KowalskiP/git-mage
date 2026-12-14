import { useEffect, useState } from "react";
import {
  azureDevOpsBegin, azureDevOpsCancel, azureDevOpsConnected, azureDevOpsDisconnect,
  azureDevOpsOrganizations, azureDevOpsPoll, azureDevOpsRepositories, type AzureDevOpsRepository,
} from "../../ipc/commands";
import { useT } from "../../i18n/useT";
import { AzureDevOpsPulls } from "./AzureDevOpsPulls";
import { DeviceSignIn } from "./DeviceSignIn";

export function AzureDevOpsPanel({ onSelect }: { onSelect?: (url: string) => void }) {
  const t = useT();
  const [connected, setConnected] = useState<boolean>();
  const [signIn, setSignIn] = useState(false);
  const [organizations, setOrganizations] = useState<string[]>([]);
  const [organization, setOrganization] = useState("");
  const [pullRepository, setPullRepository] = useState<AzureDevOpsRepository>();
  const [repositories, setRepositories] = useState<AzureDevOpsRepository[]>();
  const [error, setError] = useState("");
  const [repositoryError, setRepositoryError] = useState("");
  const [loading, setLoading] = useState(false);
  const [disconnecting, setDisconnecting] = useState(false);
  const [reload, setReload] = useState(0);

  useEffect(() => {
    let active = true;
    setLoading(true);
    setError("");
    void (async () => {
      try {
        const authenticated = await azureDevOpsConnected();
        if (!active) return;
        setConnected(authenticated);
        const available = authenticated ? await azureDevOpsOrganizations() : [];
        if (!active) return;
        setOrganizations(available);
        setOrganization((selected) => available.includes(selected) ? selected : available[0] ?? "");
      } catch (failure) {
        if (active) setError(String(failure));
      } finally {
        if (active) setLoading(false);
      }
    })();
    return () => { active = false; };
  }, [reload]);

  useEffect(() => {
    setRepositories(undefined);
    setPullRepository(undefined);
    setRepositoryError("");
    if (!organization) return;
    let active = true;
    void azureDevOpsRepositories(organization).then(
      (result) => { if (active) setRepositories(result); },
      (failure: unknown) => { if (active) setRepositoryError(String(failure)); },
    );
    return () => { active = false; };
  }, [organization, reload]);

  async function disconnect() {
    setDisconnecting(true);
    setError("");
    try {
      await azureDevOpsDisconnect();
      setConnected(false);
      setSignIn(false);
      setOrganizations([]);
      setOrganization("");
    } catch (failure) {
      setError(String(failure));
    } finally {
      setDisconnecting(false);
    }
  }

  return (
    <div className="forge-connect">
      {loading && <div role="status">{t("common.loading")}</div>}
      {error && <div role="alert">{error}</div>}
      {connected && (
        <div className="forge-tabs">
          <button type="button" className="link-btn" disabled={loading || disconnecting}
            onClick={() => setReload((value) => value + 1)}>{t("common.refresh")}</button>
          <button type="button" className="link-btn" disabled={loading || disconnecting}
            onClick={() => setSignIn((value) => !value)}>{t(signIn ? "common.cancel" : "ado.reconnect")}</button>
          <button type="button" className="link-btn link-btn--danger" disabled={loading || disconnecting}
            onClick={() => void disconnect()}>{t("forge.disconnect")}</button>
        </div>
      )}
      {(connected === false || signIn || (error && connected === undefined)) && (
        <DeviceSignIn provider="Microsoft" clientLabel="Microsoft Entra application client ID"
          hint="Enable public client flows and add Azure DevOps delegated permissions to your Entra application."
          verificationUrl="https://microsoft.com/devicelogin" disabled={loading || disconnecting}
          beginDevice={azureDevOpsBegin} pollDevice={azureDevOpsPoll} cancelDevice={azureDevOpsCancel}
          onConnected={() => { setSignIn(false); setReload((value) => value + 1); }} />
      )}
      {connected && !loading && !error && !organizations.length && <div>{t("ado.empty")}</div>}
      {organizations.length > 0 && (
        <label>
          {t("ado.organization")}
          <select className="modal-input" value={organization} disabled={loading || disconnecting}
            onChange={(event) => setOrganization(event.target.value)}>
            {organizations.map((name) => <option key={name}>{name}</option>)}
          </select>
        </label>
      )}
      {organization && !loading && !repositoryError && !repositories && <div role="status">{t("common.loading")}</div>}
      {repositoryError && <div role="alert">{repositoryError}</div>}
      {repositories && (repositories.length
        ? <ul className={onSelect ? "clone-repositories" : "forge-list"}>
            {repositories.map((repository) => <li className="forge-row" key={repository.id}>
              {onSelect
                ? <button className="link-btn" type="button" title={repository.remoteUrl}
                    onClick={() => onSelect(repository.remoteUrl)}>{repository.name}</button>
                : <button type="button" className="link-btn" title={repository.remoteUrl}
                    aria-pressed={pullRepository?.id === repository.id}
                    onClick={() => setPullRepository(repository)}>{repository.name}</button>}
            </li>)}
          </ul>
        : <div>{t("clone.empty")}</div>)}
      {!onSelect && organization && pullRepository && (
        <AzureDevOpsPulls key={JSON.stringify([organization, pullRepository.id])}
          organization={organization} repository={pullRepository} />
      )}
    </div>
  );
}
