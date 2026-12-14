import { fireEvent, render, screen } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import { BitbucketMyPulls } from "./BitbucketMyPulls";

it("shows workspace PRs alongside explicit failures and retries without selecting a workspace", async () => {
  const calls = vi.mocked(invoke);
  calls.mockImplementation((async (command: string) => {
    if (command === "bitbucket_personal_connected") return true;
    if (command === "bitbucket_my_pulls") return {
      pulls: [{
        number: 7, baseRepository: "core/service", title: "Handle retries",
        source: "fix/retry", target: "main", url: "https://bitbucket.org/core/service/pull-requests/7",
      }],
      errors: ["another-workspace — access denied"],
    };
  }) as never);

  render(<BitbucketMyPulls />);

  expect(await screen.findByRole("alert")).toHaveTextContent("another-workspace — access denied");
  expect(screen.getByRole("button", { name: "core/service #7 · Handle retries" })).toBeInTheDocument();
  expect(calls).toHaveBeenCalledWith("bitbucket_my_pulls");
  fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("another-workspace");
  expect(calls.mock.calls.filter(([name]) => name === "bitbucket_my_pulls")).toHaveLength(2);
});
