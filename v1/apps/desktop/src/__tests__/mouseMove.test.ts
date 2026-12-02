import { describe, expect, it } from "vitest";
import {
  MOUSE_MOVE_REQUIRED_SLOTS,
  bindMouseMoveSlot,
  defaultMouseMoveBindings,
  initialMouseMoveBindings,
  missingMouseMoveSlots,
  mouseMoveStatus,
} from "../mouseMove";
import { buildPalette } from "../presentation";
import type { ButtonData } from "../types";

const key = (id: string, trigger: string, role?: string): ButtonData => ({
  id,
  name: id,
  trigger,
  role,
  rect: [0, 0, 0.1, 0.1],
  action: { kind: "none" },
  double_action: { kind: "none" },
  long_action: { kind: "none" },
});

describe("mouse-move registration", () => {
  const remoteKeys = [
    key("home", "hid:12:547", "home"),
    key("up", "hid:7:82", "up"),
    key("down", "hid:7:81", "down"),
    key("left", "hid:7:80", "left"),
    key("right", "hid:7:79", "right"),
    key("ok", "hid:7:40", "ok"),
    key("back", "hid:12:548", "back"),
    key("mic", "hid:7:62", "voice"),
  ];

  it("auto-identifies up/down/left/right/ok/back and excludes the opener", () => {
    expect(MOUSE_MOVE_REQUIRED_SLOTS).toEqual(["up", "down", "left", "right", "ok"]);
    const b = defaultMouseMoveBindings(remoteKeys, "home");
    expect(b).toEqual({
      up: "up",
      down: "down",
      left: "left",
      right: "right",
      ok: "ok",
      back: "back",
    });
    expect(missingMouseMoveSlots(b)).toEqual([]);

    // When opener happens to be the OK key, OK is NOT auto-bound so the user must pick another key.
    const bOnOk = defaultMouseMoveBindings(remoteKeys, "ok");
    expect(bOnOk.ok).toBeUndefined();
    expect(missingMouseMoveSlots(bOnOk)).toEqual(["ok"]);
  });

  it("blocks binding the opener button or duplicating a key across slots", () => {
    const rOpener = bindMouseMoveSlot({}, "left", "home", "home");
    expect(rOpener.isOpener).toBe(true);
    expect(rOpener.bindings.left).toBeUndefined();

    const r1 = bindMouseMoveSlot({}, "left", "left", "home");
    expect(r1.bindings.left).toBe("left");
    const rDup = bindMouseMoveSlot(r1.bindings, "right", "left", "home");
    expect(rDup.conflict).toBe("left");
  });

  it("strips any saved binding that collides with opener", () => {
    const b = initialMouseMoveBindings(
      remoteKeys,
      { bindings: { up: "up", down: "down", left: "left", right: "right", ok: "ok" } },
      "left"
    );
    expect(b.left).toBeUndefined();
    expect(missingMouseMoveSlots(b)).toEqual(["left"]);
  });

  it("explains when not enough usable keys exist besides opener", () => {
    expect(mouseMoveStatus(remoteKeys.slice(0, 4), undefined, "home")).toContain("至少需要 5 个其他按键");
  });

  it("exposes mouse_move under 鼠标 palette group for single, double, and long gestures", () => {
    for (const gesture of ["single", "double", "long"] as const) {
      const groups = buildPalette([], "darwin", gesture);
      const mouseGroup = groups.find((g) => g.group === "鼠标");
      expect(mouseGroup?.items.some((i) => i.id === "mouse_move")).toBe(true);
      if (gesture !== "single") {
        expect(mouseGroup?.items.some((i) => i.id === "mouse:left")).toBe(false);
      }
    }
  });
});
