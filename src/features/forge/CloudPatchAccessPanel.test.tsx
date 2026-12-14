import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import { CloudPatchAccessPanel } from "./CloudPatchAccessPanel";

it("grants access to the selected organization member and reloads the permissions", async () => {
  const link = "https://gitkraken.dev/drafts/sharing";
  const token = "fixture-token";
  const member = { id: "member-1", name: "Team member", email: "member@example.test" };
  const initial = {
    draft: { title: "Test", visibility: "invite_only", organizationId: "org-1", role: "owner" },
    users: [],
    members: [member],
  };
  vi.mocked(invoke)
    .mockResolvedValueOnce(initial)
    .mockResolvedValueOnce(undefined)
    .mockResolvedValueOnce({ ...initial, users: [{ userId: member.id, role: "viewer" }] });
  render(<CloudPatchAccessPanel link={link} token={token} onDeleted={vi.fn()} />);

  fireEvent.click(screen.getByRole("button", { name: "Manage access" }));
  fireEvent.change(await screen.findByLabelText("Collaborator"), { target: { value: member.id } });
  fireEvent.click(screen.getByRole("button", { name: "Add collaborator" }));

  expect(await screen.findByText("Team member (viewer)")).toBeInTheDocument();
  expect(invoke).toHaveBeenCalledWith("change_cloud_patch_access", {
    link, token, change: { kind: "add", userId: member.id, role: "viewer" },
  });
  await waitFor(() => expect(screen.queryByLabelText("Collaborator")).not.toBeInTheDocument());
});
