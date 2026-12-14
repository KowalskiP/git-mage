import { fireEvent, render, screen } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import { HostedClonePicker } from "./HostedClonePicker";

it.each([["github", "GitHub"], ["gitlab", "GitLab"]] as const)(
  "%s shows an empty account and lets the user select a repository after refresh", async (provider, label) => {
    const url = `https://${provider}.com/team/private-repo.git`;
    const onSelect = vi.fn();
    vi.mocked(invoke).mockResolvedValueOnce([]).mockResolvedValueOnce([{ fullName: "team/private-repo", url }]);
    render(<HostedClonePicker provider={provider} onSelect={onSelect} />);
    expect(invoke).not.toHaveBeenCalled();
    fireEvent.click(screen.getByText(label));
    expect(await screen.findByText("No repositories available.")).toBeVisible();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
    fireEvent.click(await screen.findByRole("button", { name: "team/private-repo" }));
    expect(invoke).toHaveBeenCalledWith(`${provider}_list_clone_repositories`);
    expect(onSelect).toHaveBeenCalledWith(url);
  },
);
