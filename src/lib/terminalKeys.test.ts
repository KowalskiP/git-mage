import { expect, it } from "vitest";
import { terminalTabShortcut } from "./terminalKeys";

it("uses physical digit keys when Shift changes the typed character", () => {
  expect(terminalTabShortcut(new KeyboardEvent("keydown", {
    code: "Digit7", key: "/", ctrlKey: true, shiftKey: true,
  }), false)).toBe("jump:7");
  expect(terminalTabShortcut(new KeyboardEvent("keydown", {
    code: "PageDown", ctrlKey: true,
  }), false)).toBe("next");
});

it("uses Command and Option for tab commands on macOS", () => {
  expect(terminalTabShortcut(new KeyboardEvent("keydown", {
    code: "ArrowLeft", metaKey: true, altKey: true,
  }), true)).toBe("previous");
  expect(terminalTabShortcut(new KeyboardEvent("keydown", {
    code: "KeyW", metaKey: true, altKey: true,
  }), true)).toBe("close");
  expect(terminalTabShortcut(new KeyboardEvent("keydown", {
    code: "KeyW", metaKey: true,
  }), true)).toBeNull();
});
