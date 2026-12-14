import { fireEvent, render, screen } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import { GitHubSshPanel } from "./GitHubSshPanel";

it("displays GitHub's rejection and retries with the same generated public key", async () => {
  const commands = vi.mocked(invoke);
  commands.mockResolvedValueOnce({
    privatePath: "/tmp/example/id_rsa",
    publicKey: "ssh-rsa public-key",
    fingerprint: "SHA256:fixture",
  });
  commands.mockRejectedValueOnce("GitHub SSH keys (422): Validation Failed — title: invalid");
  commands.mockResolvedValueOnce(undefined);

  render(<GitHubSshPanel />);
  fireEvent.click(screen.getByRole("button", { name: /generate/i }));
  fireEvent.click(await screen.findByRole("button", { name: "Add public key to GitHub" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("title: invalid");
  expect(screen.getByText("SHA256:fixture")).toBeInTheDocument();

  fireEvent.change(screen.getByRole("textbox", { name: /title/i }), { target: { value: "Laptop" } });
  fireEvent.click(screen.getByRole("button", { name: "Add public key to GitHub" }));
  expect(await screen.findByRole("status")).toHaveTextContent("Public key added to GitHub");
  expect(commands).toHaveBeenLastCalledWith("github_upload_ssh_key", {
    title: "Laptop", publicKey: "ssh-rsa public-key",
  });
});
