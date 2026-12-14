import { useEffect, useState } from "react";
import { useT } from "../../i18n/useT";
import {
  forgeChangePullField, forgePullFieldOptions, forgePullFields,
  type PullField, type PullFieldOption, type PullFields,
} from "../../ipc/commands";

const fields = ["reviewers", "assignees", "labels", "milestone"] as const;

export function PullFieldsPanel({ path, number }: { path: string; number: number }) {
  return <PullFields key={JSON.stringify([path, number])} path={path} number={number} />;
}

function PullFields({ path, number }: { path: string; number: number }) {
  const t = useT();
  const [values, setValues] = useState<PullFields>();
  const [field, setField] = useState<PullField>("reviewers");
  const [choice, setChoice] = useState("");
  const [query, setQuery] = useState("");
  const [options, setOptions] = useState<PullFieldOption[]>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [optionsError, setOptionsError] = useState("");
  const [optionsAttempt, retryOptions] = useState(0);

  useEffect(() => {
    let cancelled = false;
    void forgePullFields(path, number).then(
      (result) => { if (!cancelled) setValues(result); },
      (failure: unknown) => { if (!cancelled) setError(String(failure)); },
    );
    return () => { cancelled = true; };
  }, [path, number]);

  useEffect(() => {
    let cancelled = false;
    void forgePullFieldOptions(path, field).then(
      (result) => { if (!cancelled) setOptions(result); },
      (failure: unknown) => { if (!cancelled) setOptionsError(String(failure)); },
    );
    return () => { cancelled = true; };
  }, [path, field, optionsAttempt]);

  function selectField(next: PullField) {
    if (next === field) return;
    setField(next);
    setOptions(undefined);
    setChoice("");
    setQuery("");
    setOptionsError("");
  }

  async function change(value: string, add: boolean) {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      await forgeChangePullField(path, number, field, value, add);
      setChoice("");
      setValues(await forgePullFields(path, number));
    } catch (failure) {
      setError(String(failure));
    } finally {
      setBusy(false);
    }
  }

  const current = field === "milestone" ? (values?.milestone ? [values.milestone] : []) : values?.[field] ?? [];
  const people = field === "reviewers" || field === "assignees";
  const key = (id: string) => people ? id.toLowerCase() : id;
  const seen = new Set(current.map(({ id }) => key(id)));
  const available = (options ?? []).filter(({ id }) => {
    const candidate = key(id);
    if (seen.has(candidate)) return false;
    seen.add(candidate);
    return true;
  });
  const selected = available.find(({ id }) => id === choice);
  const needle = query.trim().toLowerCase();
  const visible = available.filter(({ id, label }) =>
    !people || label.toLowerCase().includes(needle) || id === selected?.id);
  const placeholder = !options ? "common.loading"
    : !available.length ? "pr.field.empty"
    : !visible.length ? "pr.field.noMatches"
    : "pr.field.choose";


  return (
    <section className="pull-fields">
      <select aria-label={t("pr.fields")} value={field} disabled={busy}
        onChange={(event) => selectField(event.target.value as PullField)}>
        {fields.map((key) => <option key={key} value={key}>{t(`pr.field.${key}`)}</option>)}
      </select>
      {error && <div role="alert">{error}</div>}
      {optionsError && (
        <div>
          <div role="alert">{optionsError}</div>
          <button type="button" className="link-btn" disabled={busy} onClick={() => {
            setOptionsError("");
            retryOptions((attempt) => attempt + 1);
          }}>{t("pr.field.retryOptions")}</button>
        </div>
      )}
      {!values && !error && <p role="status">{t("common.loading")}</p>}
      {values && (
        <>
          <ul>
            {current.map(({ id, label }) => (
              <li key={id}>{label}{" "}
                <button className="link-btn" disabled={busy} onClick={() => void change(id, false)}>
                  {t("pr.field.remove")}
                </button>
              </li>
            ))}
            {field === "reviewers" && values.reviewerTeams.map(({ id, label }) => (
              <li key={`team/${id}`}>{label}</li>
            ))}
          </ul>
          {people && options && available.length > 0 && (
            <input type="search" className="exp-search" value={query} disabled={busy}
              aria-label={t("pr.field.searchPeople")} placeholder={t("pr.field.searchPeople")}
              onChange={(event) => setQuery(event.target.value)} />
          )}
          {!optionsError && (
            <div className="pr-field-choice">
              <select aria-label={t("pr.field.available")} disabled={busy || visible.length === 0}
                value={selected?.id ?? ""} onChange={(event) => setChoice(event.target.value)}>
                <option value="">{t(placeholder)}</option>
                {visible.map(({ id, label }) => <option key={id} value={id}>{label}</option>)}
              </select>
              <button className="btn" disabled={busy || !selected} onClick={() => { if (selected) void change(selected.id, true); }}>
                {t(field === "milestone" ? "pr.field.set" : "pr.field.add")}
              </button>
            </div>
          )}
        </>
      )}
    </section>
  );
}
