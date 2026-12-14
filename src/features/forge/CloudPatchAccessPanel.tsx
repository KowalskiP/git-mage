import { useState } from "react";
import {
  changeCloudPatchAccess,
  readCloudPatchAccess,
  type CloudPatchAccess,
  type CloudPatchAccessChange,
  type CloudPatchCollaboratorRole,
  type CloudPatchVisibility,
} from "../../ipc/commands";

interface Props {
  link: string;
  token: string;
  onDeleted: () => void;
}

export function CloudPatchAccessPanel({ link, token, onDeleted }: Props) {
  const [access, setAccess] = useState<CloudPatchAccess>();
  const [visibility, setVisibility] = useState<CloudPatchVisibility>("invite_only");
  const [member, setMember] = useState("");
  const [role, setRole] = useState<CloudPatchCollaboratorRole>("viewer");
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  async function load() {
    setAccess(undefined);
    const data = await readCloudPatchAccess(link, token);
    setAccess(data);
    const current = data.draft.visibility;
    if (current === "public" || current === "private" || current === "invite_only") {
      setVisibility(current);
    }
  }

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

  const change = (operation: CloudPatchAccessChange) => void run(async () => {
    await changeCloudPatchAccess(link, token, operation);
    if (operation.kind === "delete") onDeleted();
    else {
      setMember("");
      await load();
    }
  });
  const available = access?.members?.filter(({ id }) => !access.users.some((user) => user.userId === id));

  return (
    <section aria-label="Cloud Patch access">
      {!access ? <button className="btn" type="button" disabled={busy}
        onClick={() => void run(load)}>Manage access</button> : (
        <>
          <h4>Cloud Patch access</h4>
          <label>Visibility<select className="modal-input" value={visibility} disabled={busy}
            onChange={(event) => setVisibility(event.target.value as CloudPatchVisibility)}>
            <option value="invite_only">Collaborators only</option>
            <option value="private">Members of my organization with the link</option>
            <option value="public">Anyone with the link</option>
          </select></label>
          <button type="button" className="btn" disabled={busy || visibility === access.draft.visibility}
            onClick={() => change({ kind: "visibility", visibility })}>Save visibility</button>
          {access.users.length > 0 && <ul>
            {access.users.map((user) => {
              const profile = access.members?.find(({ id }) => id === user.userId);
              return <li key={user.userId}>
                {profile?.name || profile?.email || user.userId} ({user.role})
                {user.role !== "owner" && <button className="btn" type="button" disabled={busy}
                  onClick={() => change({ kind: "remove", userId: user.userId })}>Remove access</button>}
              </li>;
            })}
          </ul>}
          {access.members === null && <p role="status">GitKraken could not load organization members.</p>}
          {!!available?.length && (
            <>
              <label>Collaborator<select className="modal-input" value={member} disabled={busy}
                onChange={(event) => setMember(event.target.value)}>
                <option value="">Select an organization member</option>
                {available.map(({ id, name, email }) => <option value={id} key={id}>{name || email}</option>)}
              </select></label>
              <label>Role<select className="modal-input" value={role} disabled={busy}
                onChange={(event) => setRole(event.target.value as CloudPatchCollaboratorRole)}>
                <option value="viewer">Viewer</option>
                <option value="editor">Editor</option>
                <option value="admin">Admin</option>
              </select></label>
              <button className="btn" type="button" disabled={busy || !member}
                onClick={() => change({ kind: "add", userId: member, role })}>Add collaborator</button>
            </>
          )}
          {confirmDelete ? (
            <div role="group" aria-label="Confirm deletion">
              <p>Delete {access.draft.title} and revoke its link?</p>
              <button className="btn" type="button" disabled={busy}
                onClick={() => change({ kind: "delete" })}>Delete Cloud Patch</button>
              <button className="btn" type="button" disabled={busy} onClick={() => setConfirmDelete(false)}>Cancel</button>
            </div>
          ) : <button className="btn" type="button" disabled={busy}
            onClick={() => setConfirmDelete(true)}>Delete patch…</button>}
        </>
      )}
      {error && <p role="alert">{error}</p>}
    </section>
  );
}
