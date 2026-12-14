import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import { AiSettings } from "./AiSettings";

it("loads Azure resource details without displaying the stored key and saves replacements together", async () => {
  const endpoint = "https://team.openai.azure.com/openai/v1/";
  vi.mocked(invoke).mockImplementation((async (name: string) => {
    if (name === "ai_key_configured" || name === "ai_key_managed") return false;
    if (name === "ai_azure_resource") return { endpoint, deployment: "team-deployment" };
  }) as never);

  render(<AiSettings />);
  fireEvent.change(screen.getByRole("combobox", { name: "AI provider" }), { target: { value: "azure" } });
  const deployment = await screen.findByDisplayValue("team-deployment");
  expect(screen.getByRole("textbox", { name: "Azure resource endpoint" })).toHaveValue(endpoint);
  const key = screen.getByLabelText("API key");
  expect(key).toHaveValue("");
  fireEvent.change(deployment, { target: { value: "new-deployment" } });
  fireEvent.change(key, { target: { value: "replacement-key" } });
  fireEvent.click(screen.getByRole("button", { name: "Save key" }));
  await waitFor(() => expect(key).toHaveValue(""));
  expect(invoke).toHaveBeenCalledWith("ai_save_azure_resource", {
    endpoint, deployment: "new-deployment", key: "replacement-key",
  });
});

it("shows the managed Azure resource without allowing its credentials to be replaced", async () => {
  vi.mocked(invoke).mockImplementation((async (name: string, args: { provider?: string }) => {
    if (name === "ai_key_managed") return args.provider === "azure";
    if (name === "ai_key_configured") return false;
    if (name === "ai_azure_resource") return {
      endpoint: "https://team.openai.azure.com/openai/v1/",
      deployment: "managed-deployment",
    };
  }) as never);

  render(<AiSettings />);
  fireEvent.change(screen.getByRole("combobox", { name: "AI provider" }), { target: { value: "azure" } });
  expect(await screen.findByDisplayValue("managed-deployment")).toBeDisabled();
  expect(screen.getByRole("status")).toHaveTextContent("configured by your administrator");
  expect(screen.getByLabelText("API key")).toBeDisabled();
  expect(screen.getByLabelText("API key")).toHaveValue("");
  expect(screen.queryByRole("button", { name: "Save key" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Remove key" })).not.toBeInTheDocument();
});

it("keeps credentials read-only if the administrator policy cannot be checked", async () => {
  const mockedInvoke = vi.mocked(invoke);
  mockedInvoke.mockClear();
  mockedInvoke.mockImplementation((async (name: string, args?: { provider?: string }) => {
    if (name === "ai_key_managed" && args?.provider === "openai") throw new Error("Cannot read managed AI settings");
    if (name === "ai_key_managed" || name === "ai_key_configured") return false;
  }) as never);

  render(<AiSettings />);
  expect(await screen.findByRole("alert")).toHaveTextContent("Cannot read managed AI settings");
  expect(screen.getByLabelText("API key")).toBeDisabled();
  expect(screen.queryByRole("button", { name: "Save key" })).not.toBeInTheDocument();
  expect(mockedInvoke).not.toHaveBeenCalledWith("ai_save_key", expect.anything());

  fireEvent.change(screen.getByRole("combobox", { name: "AI provider" }), { target: { value: "anthropic" } });
  await waitFor(() => expect(screen.getByLabelText("API key")).toBeEnabled());
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
});
