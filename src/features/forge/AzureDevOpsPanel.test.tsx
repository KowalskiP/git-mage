import { fireEvent, render, screen } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import { AzureDevOpsPanel } from "./AzureDevOpsPanel";

it("loads repositories for the selected Azure DevOps organization", async () => {
  vi.mocked(invoke).mockImplementation((async (command: string, args: { organization?: string }) => {
    if (command === "azure_devops_connected") return true;
    if (command === "azure_devops_organizations") return ["first", "second"];
    if (command === "azure_devops_repositories") {
      const org = args.organization;
      return [{ id: org, name: `${org} repository`, remoteUrl: `https://dev.azure.com/${org}/project/_git/repo` }];
    }
    return undefined;
  }) as never);

  render(<AzureDevOpsPanel />);
  expect(await screen.findByText("first repository")).toBeInTheDocument();
  fireEvent.change(screen.getByRole("combobox", { name: "Organization" }), { target: { value: "second" } });
  expect(await screen.findByText("second repository")).toBeInTheDocument();
  expect(screen.queryByText("first repository")).not.toBeInTheDocument();
});
