import { describe, expect, it } from "vitest";
import {
  formatChordReadable,
  formatKeycapToken,
  parseShortcutKeyEvent,
} from "../components/ShortcutRecorder";

describe("ShortcutRecorder key parsing & visual labels", () => {
  it("uses physical e.code so macOS Option+A and Option+Space parse cleanly", () => {
    const optA = parseShortcutKeyEvent(
      {
        code: "KeyA",
        key: "å",
        altKey: true,
        ctrlKey: false,
        shiftKey: false,
        metaKey: false,
      },
      "darwin"
    );
    expect(optA).toEqual({ kind: "chord", keys: ["alt", "a"], lastSide: "" });

    const optSpace = parseShortcutKeyEvent(
      {
        code: "Space",
        key: "\u00a0",
        altKey: true,
        ctrlKey: false,
        shiftKey: false,
        metaKey: false,
      },
      "darwin"
    );
    expect(optSpace).toEqual({ kind: "chord", keys: ["alt", "space"], lastSide: "" });
  });

  it("identifies left and right modifier keys cleanly for live feedback", () => {
    const leftAlt = parseShortcutKeyEvent(
      {
        code: "AltLeft",
        key: "Alt",
        location: 1,
        altKey: true,
        ctrlKey: false,
        shiftKey: false,
        metaKey: false,
      },
      "win32"
    );
    expect(leftAlt).toEqual({
      kind: "modifier",
      token: "alt",
      side: "left",
      heldModifiers: ["alt"],
    });
    expect(formatKeycapToken("alt", "win32", "left")).toBe("左 Alt");
    expect(formatKeycapToken("alt", "darwin", "left")).toBe("左 ⌥ Option");
    expect(formatChordReadable(["cmd", "shift", "v"], "darwin")).toBe(
      "⌘ Command + ⇧ Shift + V"
    );
  });

  it("accepts bare Escape and system chords as recordable input", () => {
    const bareEscape = parseShortcutKeyEvent(
      {
        code: "Escape",
        key: "Escape",
        altKey: false,
        ctrlKey: false,
        shiftKey: false,
        metaKey: false,
      },
      "win32"
    );
    expect(bareEscape).toEqual({ kind: "chord", keys: ["esc"], lastSide: "" });

    const winL = parseShortcutKeyEvent(
      {
        code: "KeyL",
        key: "l",
        altKey: false,
        ctrlKey: false,
        shiftKey: false,
        metaKey: true,
      },
      "win32"
    );
    expect(winL).toEqual({ kind: "chord", keys: ["cmd", "l"], lastSide: "" });
  });

  it("returns explicit reasons instead of silent failure for unsupported keys", () => {
    const caps = parseShortcutKeyEvent(
      {
        code: "CapsLock",
        key: "CapsLock",
        altKey: false,
        ctrlKey: false,
        shiftKey: false,
        metaKey: false,
      },
      "darwin"
    );
    expect(caps.kind).toBe("unsupported");

    const macPrtSc = parseShortcutKeyEvent(
      {
        code: "PrintScreen",
        key: "PrintScreen",
        altKey: false,
        ctrlKey: false,
        shiftKey: false,
        metaKey: false,
      },
      "darwin"
    );
    expect(macPrtSc.kind).toBe("unsupported");
  });
});

describe("right-hand modifier triggers", () => {
  it("keeps the right side for a single modifier and labels it", async () => {
    const { modifierOnlyKeys } = await import("../components/ShortcutRecorder");
    const { keyLabel } = await import("../presentation");
    expect(modifierOnlyKeys(["alt"], "right")).toEqual(["ralt"]);
    expect(modifierOnlyKeys(["alt"], "left")).toEqual(["alt"]);
    expect(modifierOnlyKeys(["ctrl", "alt"], "right")).toEqual(["ctrl", "alt"]);
    expect(formatKeycapToken("ralt", "darwin")).toBe("右 ⌥ Option");
    expect(formatKeycapToken("ralt", "win32")).toBe("右 Alt");
    expect(keyLabel(["ralt"], "darwin")).toBe("右 ⌥ Option");
    expect(keyLabel(["ralt"], "win32")).toBe("右 Alt");
  });
});
