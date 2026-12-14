import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import { GitKrakenSettings } from "./GitKrakenSettings";

it("submits and clears the credential input through the account form", async () => {
  vi.mocked(invoke).mockResolvedValue(undefined);
  render(<GitKrakenSettings />);
  fireEvent.click(screen.getByText("GitKraken account"));
  const credential = screen.getByLabelText("GitKraken credential");
  await waitFor(() => expect(credential).toBeEnabled());
  fireEvent.change(credential, { target: { value: "fixture-credential" } });
  fireEvent.submit(credential.closest("form")!);
  expect(await screen.findByText("GitKraken credential saved in the system keychain.")).toBeInTheDocument();
  expect(invoke).toHaveBeenCalledWith("gitkraken_save_credential", { token: "fixture-credential" });
  expect(credential).toHaveValue("");
});
