import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { relaunch } from "@tauri-apps/plugin-process";
import { Update } from "@tauri-apps/plugin-updater";
import { expect, it, vi } from "vitest";
import { UpdateBanner } from "./UpdateBanner";

it("installs the update resource produced by the GitMage TLS check", async () => {
  const metadata = { rid: 42, currentVersion: "0.3.1", version: "0.3.2", rawJson: {} };
  vi.mocked(invoke).mockResolvedValueOnce(metadata);

  render(<UpdateBanner />);
  const button = await screen.findByRole("button", { name: "Update & restart" });
  expect(invoke).toHaveBeenCalledWith("check_for_updates");
  expect(Update).toHaveBeenCalledWith(metadata);

  fireEvent.click(button);
  await waitFor(() => expect(relaunch).toHaveBeenCalled());
  expect(vi.mocked(Update).mock.instances.at(-1)?.downloadAndInstall).toHaveBeenCalledOnce();
});
