import { useState } from "react";
import {
  agentRespondPermission, type AgentPermissionDecision, type AgentPermissionRequest,
} from "../../ipc/commands";

export function AgentPermission({ request, unavailable = false, openTerminal }: {
  request: AgentPermissionRequest;
  unavailable?: boolean;
  openTerminal?: () => void;
}) {
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState("");
  const disabled = submitted || unavailable;

  async function respond(decision: AgentPermissionDecision) {
    if (!request.fingerprint || disabled) return;
    setSubmitted(true);
    setError("");
    try {
      await agentRespondPermission(request.sessionId, request.id, request.fingerprint, decision);
    } catch (failure) {
      setError(String(failure));
      setSubmitted(false);
    }
  }

  return (
    <details className="agents-hint" onClick={(event) => event.stopPropagation()}>
      <summary>{request.fingerprint ? "Permission request" : "Agent prompt"} · {request.toolName}</summary>
      <pre className="agent-permission__input">{typeof request.toolInput === "string" ? request.toolInput : JSON.stringify(request.toolInput, null, 2)}</pre>
      {request.fingerprint ? (
        <>
          <button className="link-btn" disabled={disabled} onClick={() => void respond("allow")}>Allow once</button>
          <button className="link-btn link-btn--danger" disabled={disabled} onClick={() => void respond("deny")}>Deny</button>
          <button className="link-btn" disabled={disabled} onClick={() => void respond("dismiss")}>Decide in terminal</button>
        </>
      ) : <button className="link-btn" onClick={openTerminal}>Open prompt in terminal</button>}
      {error && <span role="alert">{error}</span>}
    </details>
  );
}
