import { useState } from "react";
import {
  applyCloudPatch, downloadCloudPatch, listCloudPatches, readCloudPatchDraft,
  type CloudPatchDraft, type CloudPatchListItem,
} from "../../ipc/commands";
import { useRepos } from "../../store/repos";
import { CloudPatchAccessPanel } from "./CloudPatchAccessPanel";

interface Props {
  path: string;
  branch: string;
  onClose: () => void;
}

export function CloudPatchModal({ path, branch, onClose }: Props) {
  const [targetBranch, setTargetBranch] = useState(branch);
  const repoPath = useRepos((state) => state.selected?.path);
  const activeBranch = useRepos((state) => state.status?.branch);
  const branches = useRepos((state) => state.branches);
  const repoBusy = useRepos((state) => state.busy);
  const [link, setLink] = useState("");
  const [token, setToken] = useState("");
  const [draft, setDraft] = useState<CloudPatchDraft>();
  const [available, setAvailable] = useState<CloudPatchListItem[]>();
  const [preview, setPreview] = useState<{ bytes: number[]; text: string; base: string }>();
  const [commit, setCommit] = useState(false);
  const [message, setMessage] = useState("");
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

  async function loadDraft(url: string) {
    const result = await readCloudPatchDraft(url, token);
    setLink(url);
    setDraft(result);
    setMessage(result.title);
  }

  async function switchTarget() {
    const state = useRepos.getState();
    if (state.selected?.path !== path || state.busy || !state.branches.includes(targetBranch)
      || targetBranch.startsWith("-")) {
      setError("The target branch is unavailable.");
      return;
    }
    await state.checkout(targetBranch);
    const result = useRepos.getState();
    if (result.selected?.path !== path || result.status?.branch !== targetBranch) {
      setError(result.error || "The target branch was not checked out.");
    }
  }

  async function apply() {
    const current = useRepos.getState();
    if (!preview || current.busy || current.selected?.path !== path || current.status?.branch !== targetBranch) {
      setError("The target branch changed or is busy. Open the Cloud Patch again.");
      return;
    }
    const note = commit ? message.trim() : null;
    const applying = "Applying Cloud Patch…";
    useRepos.setState({ busy: applying });
    let outcome: Awaited<ReturnType<typeof applyCloudPatch>>;
    try {
      outcome = await applyCloudPatch(path, targetBranch, preview.bytes, note, preview.base);
    } finally {
      try {
        if (useRepos.getState().selected?.path === path) {
          await Promise.all([current.refreshStatus(), current.loadGraph(), current.loadLfs()]);
        }
      } finally {
        if (useRepos.getState().busy === applying) useRepos.setState({ busy: null });
      }
    }
    const state = useRepos.getState();
    if (state.selected?.path === path) {
      if (outcome === "conflicted") {
        const changes = state.graph.find((row) => row.wip);
        if (changes) state.selectNode(changes.sha);
        useRepos.setState({ info: "Resolve the Cloud Patch conflicts in the changes panel." });
      } else {
        useRepos.setState({ info: note ? "Cloud Patch applied and committed." : "Cloud Patch applied and staged." });
      }
    }
    onClose();
  }

  const targetIsActive = repoPath === path && activeBranch === targetBranch;
  const branchChoices = [...new Set([branch, ...branches])].filter((name) => !name.startsWith("-"));

  return (
    <div className="modal-backdrop" onClick={() => { if (!busy) onClose(); }}>
      <section className="modal pull-diff-modal" role="dialog" aria-modal="true" aria-label="Open Cloud Patch"
        onClick={(event) => event.stopPropagation()}
        onKeyDown={(event) => { if (event.key === "Escape" && !busy) onClose(); }}>
        <h3>Open Cloud Patch</h3>
        <p>Repository <code>{path}</code></p>
        {!draft && (
          <form onSubmit={(event) => {
            event.preventDefault();
            void run(() => loadDraft(link));
          }}>
            <label>
              GitKraken patch link
              <input className="modal-input" autoFocus value={link} required readOnly={busy}
                onChange={(event) => setLink(event.target.value)} />
            </label>
            <label>
              GitKraken credential
              <input className="modal-input" type="password" autoComplete="off" value={token} readOnly={busy}
                placeholder="Use saved credential if empty"
                onChange={(event) => {
                  setToken(event.target.value);
                  setAvailable(undefined);
                }} />
            </label>
            <button type="submit" className="btn" disabled={busy}>Load Cloud Patch</button>
            <button type="button" className="btn" disabled={busy}
              onClick={() => void run(async () => setAvailable(await listCloudPatches(token)))}>
              Browse Cloud Patches
            </button>
          </form>
        )}
        {!draft && available && (
          <section aria-label="Available Cloud Patches">
            {available.length === 0 && <p>No published Cloud Patches are available.</p>}
            <ul>
              {available.map((entry) => (
                <li key={entry.id}>
                  <button type="button" className="btn" disabled={busy}
                    onClick={() => void run(() => loadDraft(`https://gitkraken.dev/drafts/${entry.id}`))}>
                    {entry.title}
                  </button>
                  {entry.role && <span> {entry.role === "owner" ? "Created by me" : `Shared · ${entry.role}`}</span>}
                  {entry.description && <p>{entry.description}</p>}
                </li>
              ))}
            </ul>
          </section>
        )}
        {draft && (
          <>
            {available && <button className="btn" type="button" disabled={busy} onClick={() => {
              setDraft(undefined);
              setPreview(undefined);
              setCommit(false);
            }}>Back to Cloud Patches</button>}
            <h4>{draft.title}</h4>
            {draft.description && <p>{draft.description}</p>}
            <CloudPatchAccessPanel link={link} token={token} onDeleted={onClose} />
            {draft.patches.length === 0 && <p>No changes are available for this Cloud Patch.</p>}
            {draft.patches.map((patch) => (
              <button key={patch.id} type="button" className="btn" disabled={busy}
                onClick={() => void run(async () => {
                  setPreview(undefined);
                  const bytes = await downloadCloudPatch(patch.id, token);
                  setPreview({ bytes, base: patch.baseCommitSha, text: new TextDecoder().decode(Uint8Array.from(bytes)) });
                })}>
                Preview {patch.baseBranchName ?? "patch"} · {patch.baseCommitSha.slice(0, 8)}
              </button>
            ))}
          </>
        )}
        {preview && (
          <>
            <pre tabIndex={0} aria-label="Cloud Patch preview">{preview.text}</pre>
            <label>Target branch<select className="modal-input" value={targetBranch}
              disabled={busy || !!repoBusy || repoPath !== path}
              onChange={(event) => setTargetBranch(event.target.value)}>
              {branchChoices.map((name) => <option key={name}>{name}</option>)}
            </select></label>
            {!targetIsActive && <button className="btn" type="button" disabled={busy || !!repoBusy || repoPath !== path}
              onClick={() => void run(switchTarget)}>Switch to {targetBranch}</button>}
            <label><input type="checkbox" checked={commit} disabled={busy}
              onChange={(event) => setCommit(event.target.checked)} /> Commit after applying</label>
            {commit && <label>Commit message
              <input className="modal-input" value={message} readOnly={busy}
                onChange={(event) => setMessage(event.target.value)} />
            </label>}
          </>
        )}
        {error && <p role="alert">{error}</p>}
        <div className="modal-actions">
          <button type="button" className="tbtn" disabled={busy} onClick={onClose}>Close</button>
          {preview && <button type="button" className="tbtn tbtn--primary"
            disabled={busy || !!repoBusy || !targetIsActive || (commit && !message.trim())} onClick={() => void run(apply)}>
            {commit ? "Apply and commit" : "Apply patch"}
          </button>}
        </div>
      </section>
    </div>
  );
}
