// Typed wrappers around Tauri events emitted by the Rust backend.
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

/** Fired when a watched repo changes, with a flag for changes to refs or worktree registration. */
export const onFsChange = (cb: (repoPath: string, metadataChanged: boolean) => void): Promise<UnlistenFn> =>
  listen<[string, boolean]>("repo:fs-change", (e) => cb(...e.payload));

export const onFsError = (cb: (repoPath: string, message: string, restart: boolean) => void): Promise<UnlistenFn> =>
  listen<[string, string, boolean]>("repo:fs-error", (e) => cb(...e.payload));
