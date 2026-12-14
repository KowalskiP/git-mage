import { useEffect, useState } from "react";
import { validateAgentBranch, type AgentBranchValidation } from "../../ipc/commands";
import { useT } from "../../i18n/useT";

export function useAgentBranch(path?: string, initial = "") {
  const t = useT();
  const [input, setInput] = useState({ value: initial, revision: 0 });
  const [result, setResult] = useState<{
    path: string;
    revision: number;
    status?: AgentBranchValidation;
    error?: string;
  }>();
  const branch = input.value.trim();

  useEffect(() => {
    if (!path || !branch) return;
    let active = true;
    const timer = window.setTimeout(() => {
      void validateAgentBranch(path, branch).then(
        (status) => { if (active) setResult({ path, revision: input.revision, status }); },
        (failure: unknown) => { if (active) setResult({ path, revision: input.revision, error: String(failure) }); },
      );
    }, 180);
    return () => { active = false; window.clearTimeout(timer); };
  }, [path, branch, input.revision]);

  const current = path && branch && result?.path === path && result.revision === input.revision ? result : undefined;
  const pending = !!path && !!branch && !current;
  const error = current?.error ?? (current?.status && current.status !== "available"
    ? t(`agents.branchValidation.${current.status}`) : "");

  function setValue(value: string) {
    setInput((previous) => ({ value, revision: previous.revision + 1 }));
  }

  return { value: input.value, branch, setValue, ready: current?.status === "available", pending, error };
}
