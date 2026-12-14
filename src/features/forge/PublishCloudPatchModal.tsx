import { useState } from "react";
import { previewCloudPatch, publishCloudPatch, type CloudPatchVisibility, type MergePatchTarget } from "../../ipc/commands";
import { useRepos } from "../../store/repos";
import { CloudPatchAccessPanel } from "./CloudPatchAccessPanel";

interface Props {
  path: string;
  commit: string | null;
  mergeTarget?: MergePatchTarget;
  onClose: () => void;
}

export function PublishCloudPatchModal({ path, commit, mergeTarget, onClose }: Props) {
  const [preview, setPreview] = useState<{ text: string; fingerprint: string }>();
  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [token, setToken] = useState("");
  const [visibility, setVisibility] = useState<CloudPatchVisibility>("invite_only");
  const [link, setLink] = useState("");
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
    <div className="modal-backdrop" onClick={() => { if (!busy) onClose(); }}>
      <section className="modal pull-diff-modal" role="dialog" aria-modal="true" aria-label="Publish Cloud Patch"
        onClick={(event) => event.stopPropagation()}
        onKeyDown={(event) => { if (event.key === "Escape" && !busy) onClose(); }}>
        <h3>Publish Cloud Patch</h3>
        <p>{commit ? `Commit ${commit.slice(0, 8)}` : mergeTarget ? `Changes on ${mergeTarget.branch} since its common ancestor with ${mergeTarget.remote}` : "Staged changes"} in <code>{path}</code></p>
        {link ? (
          <>
            <label>Published link<input className="modal-input" value={link} readOnly onFocus={(event) => event.target.select()} /></label>
            <CloudPatchAccessPanel link={link} token={token} onDeleted={onClose} />
          </>
        ) : (
          <form onSubmit={(event) => {
            event.preventDefault();
            if (!preview || !title.trim() || useRepos.getState().selected?.path !== path) return;
            void run(async () => {
              const published = await publishCloudPatch({
                path, commit, fingerprint: preview.fingerprint, title, description, visibility, token, ...(mergeTarget && { mergeTarget }),
              });
              setLink(published);
            });
          }}>
            <button type="button" className="btn" disabled={busy} onClick={() => void run(async () => {
              setPreview(undefined);
              setPreview(await previewCloudPatch(path, commit, mergeTarget));
            })}>{preview ? "Refresh preview" : "Preview changes"}</button>
            {preview && (
              <>
                <pre tabIndex={0} aria-label="Patch to publish">{preview.text}</pre>
                <label>Title<input className="modal-input" value={title} required readOnly={busy}
                  onChange={(event) => setTitle(event.target.value)} /></label>
                <label>Description<textarea className="modal-input" value={description} readOnly={busy}
                  onChange={(event) => setDescription(event.target.value)} /></label>
                <label>GitKraken credential<input className="modal-input" type="password" autoComplete="off"
                  value={token} placeholder="Use saved credential if empty" readOnly={busy}
                  onChange={(event) => setToken(event.target.value)} /></label>
                <label>Access<select className="modal-input" value={visibility} disabled={busy}
                  onChange={(event) => setVisibility(event.target.value as CloudPatchVisibility)}>
                  <option value="invite_only">Collaborators only</option>
                  <option value="private">Members of my organization with the link</option>
                  <option value="public">Anyone with the link</option>
                </select></label>
                <button className="tbtn tbtn--primary" type="submit"
                  disabled={busy || !title.trim()}>Publish Cloud Patch</button>
              </>
            )}
          </form>
        )}
        {error && <p role="alert">{error}</p>}
        <div className="modal-actions">
          <button type="button" className="tbtn" disabled={busy} onClick={onClose}>Close</button>
        </div>
      </section>
    </div>
  );
}
