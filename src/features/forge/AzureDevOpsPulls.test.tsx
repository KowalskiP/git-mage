import { fireEvent, render, screen } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import { AzureDevOpsPulls } from "./AzureDevOpsPulls";

it("loads another page and shows changed paths for the selected pull request", async () => {
  const repository = { id: "repo-id", name: "Repository", remoteUrl: "https://dev.azure.com/org/proj/_git/repo" };
  vi.mocked(invoke).mockImplementation((async (command: string, args: { skip?: number }) => {
    if (command === "azure_devops_pull_requests") {
      const first = args.skip === 0;
      return {
        pulls: [{
          pullRequestId: first ? 14 : 15, title: first ? "First" : "Second", status: "active",
          sourceRefName: "refs/heads/topic", targetRefName: "refs/heads/main", createdBy: { displayName: "Author" },
        }],
        nextSkip: first ? 50 : null,
      };
    }
    if (command === "azure_devops_file_diff") return { text: "--- a/old.ts\n+++ b/new.ts\n@@ -1 +1 @@\n-old\n+new", binary: false };
    return {
      description: "Full description",
      webUrl: repository.remoteUrl + "/pullrequest/15",
      iteration: 3,
      files: [{ changeType: "rename", originalPath: "/old.ts", item: { path: "/new.ts" } }],
    };
  }) as never);

  render(<AzureDevOpsPulls organization="org" repository={repository} />);
  expect(await screen.findByRole("button", { name: "#14 First" })).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "Load more" }));
  fireEvent.click(await screen.findByRole("button", { name: "#15 Second" }));

  expect(await screen.findByText("Full description")).toBeVisible();
  expect(screen.getByText(/\/old.ts → \/new.ts/)).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: /\/old.ts → \/new.ts/ }));
  expect(await screen.findByText(/-old\s+\+new/)).toBeVisible();
  expect(invoke).toHaveBeenCalledWith("azure_devops_file_diff", expect.objectContaining({ iteration: 3, number: 15 }));
  expect(screen.getByRole("button", { name: "#14 First" })).toBeVisible();
  expect(invoke).toHaveBeenCalledWith("azure_devops_pull_details", {
    organization: "org", repository: "repo-id", number: 15,
  });
});
