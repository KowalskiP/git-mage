import { renameSync, writeFileSync } from "node:fs";

export async function GitMageStatus() {
  const path = process.env.GITMAGE_AGENT_STATUS_FILE;
  if (!path) return {};

  const sessions = new Map();
  let active;
  let previous;

  function rootOf(id) {
    while (sessions.get(id)?.parent) id = sessions.get(id).parent;
    return id;
  }

  function report() {
    const session = sessions.get(active);
    const needsInput = [...sessions].some(([id, state]) => state.requests.size && rootOf(id) === active);
    const status = needsInput ? "needs-input" : session?.status ?? "waiting";
    if (status === previous) return;
    try {
      const temporaryPath = `${path}.pending`;
      writeFileSync(temporaryPath, status, { mode: 0o600 });
      renameSync(temporaryPath, path);
      previous = status;
    } catch {
      // The terminal can outlive the status watcher during application shutdown.
    }
  }

  function sessionFor(id) {
    if (!sessions.has(id)) sessions.set(id, { status: "waiting", requests: new Set() });
    return sessions.get(id);
  }

  report();
  return {
    event: async ({ event: { type, properties } }) => {
      if (type === "session.created" || type === "session.updated") {
        const { id = properties.sessionID, parentID } = properties.info ?? properties;
        sessionFor(id).parent = parentID;
        return;
      }
      if (type === "session.deleted") {
        const id = properties.info?.id ?? properties.sessionID;
        sessions.delete(id);
        if (active === id) active = undefined;
        report();
        return;
      }

      const id = properties?.sessionID ?? properties?.form?.sessionID;
      if (!id) return;
      const session = sessionFor(id);
      switch (type) {
        case "session.execution.started":
        case "session.status":
          session.status = properties.status?.type === "idle" ? "waiting" : "working";
          if (!session.parent && (session.status === "working" || active === undefined)) active = id;
          break;
        case "session.execution.succeeded":
        case "session.execution.failed":
        case "session.execution.interrupted":
        case "session.idle":
        case "session.error":
          session.status = "waiting";
          session.requests.clear();
          break;
        case "permission.asked":
        case "permission.updated":
        case "question.asked":
        case "form.created":
          session.requests.add(properties.id ?? properties.form?.id);
          active = rootOf(id);
          break;
        case "permission.replied":
        case "question.replied":
        case "question.rejected":
        case "form.replied":
        case "form.cancelled":
          session.requests.delete(properties.requestID ?? properties.permissionID ?? properties.id);
          break;
        default:
          return;
      }
      report();
    },
  };
}
