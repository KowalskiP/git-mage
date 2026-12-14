import { expect, it, vi } from "vitest";
import { preserveMacTerminalSelection } from "./terminalSelection";

it("keeps the existing selection when WebKit sends Ctrl-click and opens the context menu", async () => {
  const host = document.createElement("div");
  const xterm = document.createElement("div");
  host.append(xterm);
  const terminal = { hasSelection: vi.fn(() => true), options: { rightClickSelectsWord: true } };
  const dispose = preserveMacTerminalSelection(host, terminal, "MacIntel");

  const mouseDown = vi.fn();
  const selectWord = vi.fn();
  xterm.addEventListener("mousedown", mouseDown);
  xterm.addEventListener("contextmenu", () => selectWord(terminal.options.rightClickSelectsWord));

  const ctrlClick = new MouseEvent("mousedown", { button: 0, ctrlKey: true, bubbles: true, cancelable: true });
  xterm.dispatchEvent(ctrlClick);
  expect(ctrlClick.defaultPrevented).toBe(true);
  expect(mouseDown).not.toHaveBeenCalled();

  const contextMenu = new MouseEvent("contextmenu", { button: 2, bubbles: true, cancelable: true });
  xterm.dispatchEvent(contextMenu);
  expect(selectWord).toHaveBeenLastCalledWith(false);
  expect(contextMenu.defaultPrevented).toBe(false);
  await Promise.resolve();
  expect(terminal.options.rightClickSelectsWord).toBe(true);

  xterm.dispatchEvent(new MouseEvent("mousedown", { button: 0, bubbles: true }));
  expect(mouseDown).toHaveBeenCalledOnce();
  terminal.hasSelection.mockReturnValue(false);
  xterm.dispatchEvent(contextMenu);
  expect(selectWord).toHaveBeenLastCalledWith(true);

  dispose();
  terminal.hasSelection.mockReturnValue(true);
  xterm.dispatchEvent(new MouseEvent("mousedown", { button: 0, ctrlKey: true, bubbles: true }));
  expect(mouseDown).toHaveBeenCalledTimes(2);
});
