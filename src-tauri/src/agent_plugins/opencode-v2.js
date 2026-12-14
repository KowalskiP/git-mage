import { GitMageStatus } from "./opencode-status.js";

export default {
  id: "gitmage.status",
  async setup(context) {
    const { event: track } = await GitMageStatus();
    if (!track) return;

    const controller = new AbortController();
    const types = [
      "session.created", "session.deleted", "session.execution.started",
      "session.execution.succeeded", "session.execution.failed", "session.execution.interrupted",
      "permission.asked", "permission.replied", "form.created", "form.replied", "form.cancelled",
    ];
    void (async () => {
      try {
        for await (const { type, data } of context.event.subscribe({ types, signal: controller.signal })) {
          await track({ event: { type, properties: data } });
        }
      } catch (error) {
        if (!controller.signal.aborted) console.error("GitMage status event stream ended", error);
      }
    })();
    return () => controller.abort();
  },
};
