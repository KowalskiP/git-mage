import { formatBinding } from "./keymap";

export type TerminalTabAction = "new" | "close" | "previous" | "next" | `jump:${number}`;

export function terminalTabAction(command: string): TerminalTabAction | null {
  if (command === "new" || command === "close" || command === "previous" || command === "next") return command;
  return /^jump:[1-9]$/.test(command) ? command as TerminalTabAction : null;
}

export function terminalTabShortcut(event: KeyboardEvent, mac: boolean): TerminalTabAction | null {
  const modifier = mac
    ? event.metaKey && event.altKey && !event.ctrlKey && !event.shiftKey
    : event.ctrlKey && !event.metaKey && !event.altKey;
  if (!modifier) return null;
  if (!event.shiftKey) {
    if (event.code === (mac ? "ArrowLeft" : "PageUp")) return "previous";
    if (event.code === (mac ? "ArrowRight" : "PageDown")) return "next";
  }
  if (event.shiftKey === mac) return null;
  if (event.code === "KeyN") return "new";
  if (event.code === "KeyW") return "close";
  return /^Digit[1-9]$/.test(event.code) ? `jump:${Number(event.code.slice(-1))}` : null;
}

export function terminalTabChords(mac: boolean) {
  const control = mac ? "mod+alt+" : "mod+shift+";
  return {
    new: formatBinding(control + "n"),
    close: formatBinding(control + "w"),
    previous: formatBinding(mac ? "mod+alt+left" : "mod+PageUp"),
    next: formatBinding(mac ? "mod+alt+right" : "mod+PageDown"),
    jump: formatBinding(control + "1") + "–9",
  };
}
