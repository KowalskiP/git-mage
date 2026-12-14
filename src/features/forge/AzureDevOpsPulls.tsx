import { gitKrakenReviewUrl } from "./gitKrakenReview";
import { useEffect, useState } from "react";
import {
  azureDevOpsFileDiff, azureDevOpsPullDetails, azureDevOpsPullRequests, openExternal,
  type AzureFileChange, type AzureFileDiff, type AzureDevOpsRepository, type AzurePullDetails, type AzurePullRequest, type AzurePullStatus,
} from "../../ipc/commands";
import { useDiffSearch } from "../useDiffSearch";
import { useT } from "../../i18n/useT";

const statuses: AzurePullStatus[] = ["active", "completed", "abandoned", "all"];
const branch = (ref: string) => ref.replace(/^refs\/heads\//, "");

export function AzureDevOpsPulls({ organization, repository }: {
  organization: string;
  repository: AzureDevOpsRepository;
}) {
  const t = useT();
  const [status, setStatus] = useState<AzurePullStatus>("active");
  const [pulls, setPulls] = useState<AzurePullRequest[]>([]);
  const [skip, setSkip] = useState(0);
  const [retry, setRetry] = useState(0);
  const [next, setNext] = useState<number | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [selected, setSelected] = useState<number>();

  useEffect(() => {
    let active = true;
    setLoading(true);
    setError("");
    void azureDevOpsPullRequests(organization, repository.id, status, skip).then(
      (page) => {
        if (!active) return;
        setPulls((previous) => {
          const merged = new Map((skip ? previous : []).map((pull) => [pull.pullRequestId, pull]));
          for (const pull of page.pulls) merged.set(pull.pullRequestId, pull);
          return [...merged.values()];
        });
        setNext(page.nextSkip);
      },
      (failure: unknown) => { if (active) setError(String(failure)); },
    ).finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [organization, repository.id, status, skip, retry]);

  return (
    <section>
      <h4>{repository.name} · {t("ado.pulls")}</h4>
      <label>
        {t("ado.pullStatus")}
        <select className="modal-input" value={status} onChange={(event) => {
          setStatus(event.target.value as AzurePullStatus);
          setSkip(0);
          setNext(null);
          setSelected(undefined);
          setPulls([]);
        }}>
          {statuses.map((value) => <option key={value} value={value}>{t(`ado.pullStatus.${value}`)}</option>)}
        </select>
      </label>
      {loading && <div role="status">{t("common.loading")}</div>}
      {error && (
        <div role="alert">
          {error}
          <button type="button" className="link-btn" onClick={() => setRetry((value) => value + 1)}>
            {t("common.refresh")}
          </button>
        </div>
      )}
      {!loading && !error && !pulls.length && <div>{t("exp.noPulls")}</div>}
      <ul className="forge-list">
        {pulls.map((pull) => (
          <li className="forge-row" key={pull.pullRequestId}>
            <button type="button" className="link-btn" aria-expanded={selected === pull.pullRequestId}
              onClick={() => setSelected(selected === pull.pullRequestId ? undefined : pull.pullRequestId)}>
              #{pull.pullRequestId} {pull.title}
            </button>
            <span className="forge-meta">
              {pull.isDraft ? `${t("ado.draft")} · ` : ""}
              {branch(pull.sourceRefName)} → {branch(pull.targetRefName)} · {pull.createdBy.displayName}
            </span>
          </li>
        ))}
      </ul>
      {next !== null && <button className="tbtn" disabled={loading || !!error}
        onClick={() => setSkip(next)}>{t("ado.more")}</button>}
      {selected !== undefined && (
        <AzurePullDetail key={selected} organization={organization} repository={repository.id} number={selected} />
      )}
    </section>
  );
}

function AzurePullDetail({ organization, repository, number }: { organization: string; repository: string; number: number }) {
  const t = useT();
  const [details, setDetails] = useState<AzurePullDetails>();
  const [selectedFile, setSelectedFile] = useState<AzureFileChange>();
  const [error, setError] = useState("");
  useEffect(() => {
    let active = true;
    void azureDevOpsPullDetails(organization, repository, number).then(
      (value) => { if (active) setDetails(value); },
      (failure: unknown) => { if (active) setError(String(failure)); },
    );
    return () => { active = false; };
  }, [organization, repository, number]);

  if (!details) return <div role={error ? "alert" : "status"}>{error || t("common.loading")}</div>;
  const reviewUrl = gitKrakenReviewUrl(details.webUrl);
  return (
    <section aria-label={`#${number}`}>
      <button className="link-btn" onClick={() => void openExternal(details.webUrl).catch((failure) => setError(String(failure)))}>
        {t("ado.open")}
      </button>
      {reviewUrl && <button className="link-btn" onClick={() => {
        void openExternal(reviewUrl).catch((failure) => setError(String(failure)));
      }}>{t("pr.reviewOnGitKraken")}</button>}
      {error && <div role="alert">{error}</div>}
      {details.description && <pre className="detail-body">{details.description}</pre>}
      <h4>{t("ado.changedFiles")}</h4>
      <ul className="clone-repositories">
        {details.files.map((file, index) => (
          <li key={JSON.stringify([file.item.path, index])}>
            <span className="forge-meta">{file.changeType} </span>
            <button type="button" className="link-btn" aria-expanded={file === selectedFile}
              onClick={() => setSelectedFile(file === selectedFile ? undefined : file)}>
              {file.originalPath && file.originalPath !== file.item.path ? `${file.originalPath} → ` : ""}
              {file.item.path}
            </button>
          </li>
        ))}
      </ul>
      {selectedFile && (
        <AzureFilePreview key={JSON.stringify([details.iteration, selectedFile.item.path, selectedFile.originalPath])}
          organization={organization} repository={repository} number={number}
          iteration={details.iteration} file={selectedFile} />
      )}
    </section>
  );
}


function AzureFilePreview({ organization, repository, number, iteration, file }: {
  organization: string;
  repository: string;
  number: number;
  iteration: number;
  file: AzureFileChange;
}) {
  const t = useT();
  const [result, setResult] = useState<AzureFileDiff>();
  const [error, setError] = useState("");
  const search = useDiffSearch<HTMLPreElement>(result);

  useEffect(() => {
    let active = true;
    void azureDevOpsFileDiff(organization, repository, number, iteration, file).then(
      (diff) => { if (active) setResult(diff); },
      (failure: unknown) => { if (active) setError(String(failure)); },
    );
    return () => { active = false; };
  }, [organization, repository, number, iteration, file]);

  if (error) return <div role="alert">{error}</div>;
  if (!result) return <div role="status">{t("common.loading")}</div>;
  if (result.binary) return <div>{t("ado.binaryDiff")}</div>;
  if (!result.text) return <div>{t("pr.emptyDiff")}</div>;
  return (
    <div onKeyDown={search.onKeyDown}>
      {search.searchBar}
      <pre className="azure-file-diff" ref={search.viewport} tabIndex={0}>
        <span data-diff-text>{result.text}</span>
      </pre>
    </div>
  );
}
