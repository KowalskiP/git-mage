import { act, renderHook, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { useAgentBranch } from "./useAgentBranch";

it("requires a fresh result after the same branch name is cleared and retyped", async () => {
  const mock = vi.mocked(invoke);
  mock.mockResolvedValueOnce("available");
  let finish: ((value: string) => void) | undefined;
  mock.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }) as never);

  const { result } = renderHook(() => useAgentBranch("/tmp/repo", "feature"));
  expect(result.current.ready).toBe(false);
  await waitFor(() => expect(result.current.ready).toBe(true));
  act(() => {
    result.current.setValue("");
    result.current.setValue("feature");
  });
  expect(result.current.ready).toBe(false);
  expect(result.current.pending).toBe(true);

  await waitFor(() => expect(finish).toBeDefined());
  await act(async () => finish?.("exists"));
  expect(result.current.ready).toBe(false);
  expect(result.current.error).toContain("already");
});
