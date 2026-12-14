import { useEffect, useState } from "react";
import { hostedCloneRepositories, type HostedCloneProvider } from "../../ipc/commands";
import { useT } from "../../i18n/useT";

type Repositories = Awaited<ReturnType<typeof hostedCloneRepositories>>;

export function HostedClonePicker({ provider, onSelect }: { provider: HostedCloneProvider; onSelect: (url: string) => void }) {
  const t = useT();
  const name = provider === "github" ? "GitHub" : "GitLab";
  const [expanded, setExpanded] = useState(false);
  const [refresh, setRefresh] = useState(0);
  const [repositories, setRepositories] = useState<Repositories>();
  const [error, setError] = useState("");
  const [query, setQuery] = useState("");
  const loading = expanded && repositories === undefined && !error;

  useEffect(() => {
    if (!expanded) return;
    let active = true;
    setRepositories(undefined);
    setError("");
    void hostedCloneRepositories(provider).then(
      (items) => { if (active) setRepositories(items); },
      (failure: unknown) => { if (active) setError(String(failure)); },
    );
    return () => { active = false; };
  }, [expanded, refresh, provider]);

  const matches = repositories?.filter(({ fullName }) => fullName.toLowerCase().includes(query.trim().toLowerCase()));
  return (
    <details onToggle={(event) => setExpanded(event.currentTarget.open)}>
      <summary>{name}</summary>
      {loading && <div role="status">{t("common.loading")}</div>}
      {error && <div role="alert">{error}</div>}
      {!loading && repositories === null && <div>{t("clone.hostedConnect", { provider: name })}</div>}
      {expanded && !loading && <button type="button" className="tbtn" onClick={() => setRefresh((value) => value + 1)}>
        {t("common.refresh")}
      </button>}
      {!!repositories?.length && (
        <input type="search" className="modal-input" value={query} aria-label={t("clone.search")}
          placeholder={t("clone.search")} onChange={(event) => setQuery(event.target.value)} />
      )}
      {matches && (
        matches.length ? <ul className="clone-repositories">
          {matches.map(({ fullName, url }) => (
            <li key={fullName}><button type="button" className="link-btn" onClick={() => onSelect(url)}>{fullName}</button></li>
          ))}
        </ul> : <div role="status">{t("clone.empty")}</div>
      )}
    </details>
  );
}
