import type { Terminal } from "@xterm/xterm";

/** Keep an existing xterm selection available for the native macOS context menu. */
export function preserveMacTerminalSelection(
  host: HTMLElement,
  terminal: Pick<Terminal, "hasSelection" | "options">,
  platform = navigator.platform,
): () => void {
  if (!/^Mac/i.test(platform)) return () => {};

  let restore = false;
  function restoreWordSelection() {
    if (!restore) return;
    restore = false;
    terminal.options.rightClickSelectsWord = true;
  }

  function onMouseDown(event: MouseEvent) {
    // WebKit can deliver a primary mouse-down before the secondary-click menu.
    if (event.button !== 0 || !event.ctrlKey || !terminal.hasSelection()) return;
    event.preventDefault();
    event.stopPropagation();
  }

  function onContextMenu() {
    // Let xterm prepare the selected text for native Copy without reselecting a
    // word under the cursor. Keep normal word selection when there is no selection.
    if (!terminal.hasSelection() || !terminal.options.rightClickSelectsWord) return;
    terminal.options.rightClickSelectsWord = false;
    restore = true;
    queueMicrotask(restoreWordSelection);
  }

  host.addEventListener("mousedown", onMouseDown, true);
  host.addEventListener("contextmenu", onContextMenu, true);
  return () => {
    host.removeEventListener("mousedown", onMouseDown, true);
    host.removeEventListener("contextmenu", onContextMenu, true);
    restoreWordSelection();
  };
}
