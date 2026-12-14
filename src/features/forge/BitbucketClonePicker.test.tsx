import { fireEvent, render, screen } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import { BitbucketClonePicker } from "./BitbucketClonePicker";

it("returns a repository URL from a successful workspace even when another workspace fails", async () => {
  const url = "https://bitbucket.org/team/private-repo.git";
  const onSelect = vi.fn();
  vi.mocked(invoke).mockImplementation((async (command: string) => {
    if (command === "bitbucket_personal_connected") return true;
    return {
      repositories: [{ fullName: "team/private-repo", url }],
      errors: ["restricted — access denied"],
    };
  }) as never);

  render(<BitbucketClonePicker onSelect={onSelect} />);
  expect(invoke).not.toHaveBeenCalledWith("bitbucket_clone_repositories");
  fireEvent.click(screen.getByText("Browse Bitbucket repositories"));
  const repository = await screen.findByRole("button", { name: "team/private-repo" });
  expect(screen.getByRole("alert")).toHaveTextContent("restricted — access denied");
  fireEvent.click(repository);
  expect(onSelect).toHaveBeenCalledWith(url);
});
