import { act, fireEvent, render, screen } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import { TeamConflictStatus } from "./TeamConflictStatus";

it("shares committed activity only from the explicit action for the selected organization", async () => {
  const path = "/repo";
  const target = "team/origin/main";
  const branch = "topic";
  vi.mocked(invoke).mockImplementation(async (command) => {
    if (command === "gitkraken_organizations") return [{ id: "org-1", name: "Team One" }];
    return null;
  });
  const { container } = render(<TeamConflictStatus path={path} target={target} branch={branch} targetConflict={false} />);
  fireEvent.click(container.querySelector("summary")!);
  fireEvent.click(screen.getByRole("button", { name: "Load organizations" }));
  fireEvent.change(await screen.findByRole("combobox", { name: "Organization" }), { target: { value: "org-1" } });
  expect(screen.getByText(/Share branch names, commit IDs, changed file paths, and line ranges/)).toBeVisible();
  expect(invoke).not.toHaveBeenCalledWith("publish_team_activity", expect.anything());
  expect(invoke).not.toHaveBeenCalledWith("cloud_team_conflicts", expect.anything());

  fireEvent.click(screen.getByRole("button", { name: "Share committed activity" }));
  expect(await screen.findByText("Committed activity shared.")).toBeInTheDocument();
  expect(invoke).toHaveBeenCalledWith("publish_team_activity", { path, target, branch, organization: "org-1", token: "" });

  expect(invoke).not.toHaveBeenCalledWith("withdraw_team_activity", expect.anything());
  fireEvent.click(screen.getByRole("button", { name: "Withdraw shared activity" }));
  expect(await screen.findByText("Shared activity withdrawn.")).toBeInTheDocument();
  expect(invoke).toHaveBeenCalledWith("withdraw_team_activity", { path, organization: "org-1", token: "" });
});

it("refreshes the saved organization automatically and pauses when the target branch conflicts", async () => {
  const path = "/repo";
  const target = "team/origin/main";
  const branch = "topic";
  const props = { path, target, branch };
  vi.useFakeTimers();
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === "get_setting" && args && "key" in args && args.key === `conflict.teamActivity.${path}`) {
      return JSON.stringify({ id: "org-1", name: "Team One" });
    }
    if (command === "cloud_team_conflicts") return [{ userId: "peer", branch: "peer/topic", files: ["message.txt"] }];
    return null;
  });
  const requests = () => vi.mocked(invoke).mock.calls.filter(([command]) => command === "cloud_team_conflicts");
  const view = render(<TeamConflictStatus {...props} targetConflict={false} />);
  try {
    await act(async () => {});
    expect(screen.getByText("Team conflicts (1)")).toBeInTheDocument();
    expect(requests()).toEqual([["cloud_team_conflicts", { ...props, organization: "org-1", token: "" }]]);
    await act(async () => { await vi.advanceTimersByTimeAsync(30_000); });
    expect(requests()).toHaveLength(2);

    view.rerender(<TeamConflictStatus {...props} targetConflict />);
    await act(async () => { await vi.advanceTimersByTimeAsync(30_000); });
    expect(requests()).toHaveLength(2);
    expect(screen.getByText("Team conflicts")).toBeInTheDocument();
    expect(invoke).not.toHaveBeenCalledWith("publish_team_activity", expect.anything());
  } finally {
    view.unmount();
    vi.useRealTimers();
  }
});

it("waits for an in-flight automatic share before withdrawing it and keeps checks enabled", async () => {
  const props = { path: "/repo", target: "team/origin/main", branch: "topic" };
  let finishShare!: (fingerprint: string) => void;
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === "get_setting" && args && "key" in args && args.key === "conflict.teamActivity./repo") {
      return JSON.stringify({ id: "org-1", name: "Team One", share: true });
    }
    if (command === "sync_team_activity") return new Promise<string>((resolve) => { finishShare = resolve; });
    if (command === "cloud_team_conflicts") return [];
    return null;
  });

  const { container } = render(<TeamConflictStatus {...props} targetConflict={false} />);
  fireEvent.click(container.querySelector("summary")!);
  const stop = await screen.findByRole("button", { name: "Stop sharing and withdraw activity" });
  expect(invoke).toHaveBeenCalledWith("sync_team_activity", { ...props, organization: "org-1", previous: null });
  await act(async () => { fireEvent.click(stop); });

  expect(invoke).not.toHaveBeenCalledWith("withdraw_team_activity", expect.anything());
  await act(async () => finishShare("receipt"));
  expect(invoke).toHaveBeenCalledWith("withdraw_team_activity", { path: props.path, organization: "org-1", token: "" });
  expect(invoke).toHaveBeenCalledWith("set_setting", {
    key: "conflict.teamActivity./repo", value: JSON.stringify({ id: "org-1", name: "Team One", share: false }),
  });
  expect(screen.getByText("Automatically checking activity in Team One.")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Automatically share committed activity" })).toBeEnabled();
});

it("offers a Cloud Patch from an overlap whose branch is only available from GitKraken", async () => {
  const props = { path: "/repo", target: "team/origin/main", branch: "topic" };
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === "get_setting" && args && "key" in args && args.key === "conflict.teamActivity./repo") {
      return JSON.stringify({ id: "org-1", name: "Team One" });
    }
    if (command === "cloud_team_conflicts") return [{ userId: "peer", branch: "peer/unpublished", files: ["message.txt"] }];
    if (command === "gitkraken_organization_members") return [{ id: "peer", name: "Team Member", email: "member@example.test" }];
    if (command === "preview_cloud_patch") return { text: "+local change", fingerprint: "preview" };
    return null;
  });
  const { container } = render(<TeamConflictStatus {...props} targetConflict={false} />);
  fireEvent.click(container.querySelector("summary")!);
  expect(await screen.findByText("peer/unpublished")).toBeVisible();
  expect(await screen.findByText(/Team Member/)).toBeVisible();
  expect(screen.queryByText(/member@example.test/)).not.toBeInTheDocument();
  expect(invoke).toHaveBeenCalledWith("gitkraken_organization_members", { org: "org-1", token: "" });
  expect(invoke).not.toHaveBeenCalledWith("publish_cloud_patch", expect.anything());

  fireEvent.click(screen.getByRole("button", { name: "Publish branch as Cloud Patch" }));
  fireEvent.click(screen.getByRole("button", { name: "Preview changes" }));
  expect(await screen.findByLabelText("Patch to publish")).toHaveTextContent("+local change");
  expect(invoke).toHaveBeenCalledWith("preview_cloud_patch", {
    path: props.path, commit: null, mergeTarget: { branch: props.branch, remote: props.target },
  });
  expect(invoke).not.toHaveBeenCalledWith("publish_cloud_patch", expect.anything());
});

it("remembers hidden cloud warnings for the local branch and lets the user restore them", async () => {
  const props = { path: "/repo", target: "origin/main", branch: "topic" };
  const ignoredKey = "conflict.teamIgnoredBranches./repo";
  let saved = "";
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    const key = args && "key" in args ? args.key : undefined;
    if (command === "get_setting" && key === "conflict.teamActivity./repo") {
      return JSON.stringify({ id: "org-1", name: "Team One" });
    }
    if (command === "get_setting" && key === ignoredKey) return saved;
    if (command === "set_setting" && key === ignoredKey && args && "value" in args) saved = String(args.value);
    if (command === "cloud_team_conflicts") return [{ userId: "peer", branch: "peer/topic", files: ["message.txt"] }];
    return null;
  });
  const first = render(<TeamConflictStatus {...props} targetConflict={false} />);
  fireEvent.click(first.container.querySelector("summary")!);
  fireEvent.click(await screen.findByRole("button", { name: "Hide cloud warnings for this branch" }));
  expect(await screen.findByRole("button", { name: "Show cloud warnings for topic" })).toBeVisible();
  expect(screen.queryByText("peer/topic")).not.toBeInTheDocument();
  expect(saved).toBe('["topic"]');
  first.unmount();

  const second = render(<TeamConflictStatus {...props} targetConflict={false} />);
  fireEvent.click(second.container.querySelector("summary")!);
  expect(await screen.findByRole("button", { name: "Show cloud warnings for topic" })).toBeVisible();
  expect(screen.queryByText("peer/topic")).not.toBeInTheDocument();

  fireEvent.click(screen.getByRole("button", { name: "Show cloud warnings for topic" }));
  expect(await screen.findByText("peer/topic")).toBeVisible();
  expect(saved).toBe("[]");
});

it("lets the user review a conflicting author's invitation before sending it", async () => {
  const props = { path: "/repo", target: "origin/main", branch: "topic" };
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === "get_setting" && args && "key" in args && args.key === "conflict.team./repo") {
      return "peer@example.test";
    }
    if (command === "preview_team_merge_conflicts") {
      return [{ remote: "origin/peer", authors: ["peer@example.test", "existing@example.test"], files: ["message.txt"] }];
    }
    if (command === "gitkraken_organizations") return [{ id: "org-1", name: "Team One" }];
    if (command === "gitkraken_organization_members") {
      return [{ id: "existing", email: "existing@example.test", name: "Existing Member" }];
    }
    return null;
  });
  const { container } = render(<TeamConflictStatus {...props} targetConflict={false} />);
  fireEvent.click(container.querySelector("summary")!);
  fireEvent.click(screen.getByRole("button", { name: "Load organizations" }));
  fireEvent.change(await screen.findByRole("combobox", { name: "Organization" }), { target: { value: "org-1" } });
  fireEvent.click(await screen.findByRole("button", { name: "Invite peer@example.test" }));
  expect(screen.queryByRole("button", { name: "Invite existing@example.test" })).not.toBeInTheDocument();
  expect(screen.getByText("Send an invitation to peer@example.test to join Team One?")).toBeVisible();
  expect(invoke).not.toHaveBeenCalledWith("invite_conflict_author", expect.anything());
  fireEvent.click(screen.getByRole("button", { name: "Send invitation" }));
  expect(await screen.findByText("Invitation requested.")).toBeVisible();
  expect(invoke).toHaveBeenCalledWith("invite_conflict_author", {
    organization: "org-1", email: "peer@example.test", token: "",
  });
});
