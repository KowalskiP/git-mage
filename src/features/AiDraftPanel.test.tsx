import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import { aiCommitPlan, type CommitPlanProgress } from "../ipc/commands";
import { AiDraftPanel } from "./AiDraftPanel";

it("loads a cloud catalog without generating until the user requests a draft", async () => {
  vi.mocked(invoke).mockImplementation((async (command: string) => {
    if (command === "ai_cloud_models") return ["gpt-5.6-terra", "gpt-6-astra"];
    if (command === "get_setting") return "gpt-6-astra";
  }) as never);

  const createDraft = vi.fn(async () => "Proposed description");
  render(<AiDraftPanel createDraft={createDraft} renderDraft={(draft) => <p>{draft}</p>} />);
  fireEvent.click(screen.getByRole("button", { name: "Draft with AI" }));
  fireEvent.change(screen.getByRole("combobox", { name: "AI provider" }), { target: { value: "openai" } });
  expect(screen.getByText("Generating a draft sends the relevant Git changes to OpenAI.")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Load models" }));
  expect(await screen.findByRole("combobox", { name: "AI model" })).toHaveValue("gpt-6-astra");
  expect(invoke).toHaveBeenCalledWith("ai_cloud_models", { provider: "openai" });
  expect(createDraft).not.toHaveBeenCalled();

  fireEvent.click(screen.getByRole("button", { name: "Generate draft" }));
  expect(await screen.findByText("Proposed description")).toBeInTheDocument();
  expect(createDraft).toHaveBeenCalledWith("cloud:openai:gpt-6-astra", expect.any(Function));
});

it("shows commit plan progress from the request channel until the preview is ready", async () => {
  let finish!: (value: unknown) => void;
  let progress!: (stage: CommitPlanProgress) => void;
  vi.mocked(invoke).mockImplementation((async (command: string, args: Record<string, unknown>) => {
    if (command === "ai_models") return ["test:latest"];
    if (command === "ai_commit_plan") {
      progress = (args.progress as { onmessage: typeof progress }).onmessage;
      return new Promise((resolve) => { finish = resolve; });
    }
  }) as never);

  render(<AiDraftPanel createDraft={(model, update) => aiCommitPlan("/repo", model, update)}
    renderDraft={() => <p>Plan is ready</p>} />);
  fireEvent.click(screen.getByRole("button", { name: "Draft with AI" }));
  fireEvent.click(screen.getByRole("button", { name: "Load models" }));
  fireEvent.click(await screen.findByRole("button", { name: "Generate draft" }));
  await waitFor(() => expect(progress).toBeTypeOf("function"));

  act(() => progress({ stage: "generating", files: 2, hunks: 3, commits: 0 }));
  expect(screen.getByRole("status")).toHaveTextContent("files in patch: 2, hunks: 3");
  act(() => progress({ stage: "retrying" }));
  expect(screen.getByRole("status")).toHaveTextContent("Retrying an invalid plan");
  await act(async () => finish({}));
  expect(screen.getByText("Plan is ready")).toBeInTheDocument();
  expect(screen.queryByRole("status")).not.toBeInTheDocument();
});
