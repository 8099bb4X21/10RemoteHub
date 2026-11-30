import { describe, expect, it } from "vitest";
import {
  REQUIRED_SLOTS,
  bindSlot,
  defaultBindings,
  initialBindings,
  missingSlots,
  nineKeyStatus,
  shareBindings,
} from "../nineKey";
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

const digits = Array.from({ length: 10 }, (_, d) =>
  key(`n${d}`, d === 0 ? "hid:7:39" : `hid:7:${29 + d}`)
);

describe("nine-key registration", () => {
  it("requires all 16 slots including # and 返回", () => {
    expect(REQUIRED_SLOTS).toHaveLength(16);
    expect(REQUIRED_SLOTS).toContain("mode");
    expect(REQUIRED_SLOTS).toContain("back");
  });

  it("auto-identifies digits, arrows, OK and back from standard codes", () => {
    const b = defaultBindings([
      ...digits,
      key("l", "hid:7:80"),
      key("ok", "hid:7:40"),
      key("r", "hid:7:79"),
      key("esc", "hid:7:41"),
      key("mic", "hid:7:62", "voice"),
    ]);
    expect(b["1"]).toBe("n1");
    expect(b["0"]).toBe("n0");
    expect(b.confirm).toBe("ok");
    expect(b.back).toBe("esc");
    expect(missingSlots(b)).toEqual(["symbols", "mode"]);
  });

  it("lets any learned key fill any slot, but one key holds one slot", () => {
    const vol = key("vol", "hid:12:233");
    let r = bindSlot({}, "1", vol.id);
    expect(r.bindings["1"]).toBe("vol");
    r = bindSlot(r.bindings, "mode", vol.id);
    expect(r.conflict).toBe("1");
  });

  it("prefers saved bindings over auto-identified ones and drops stale keys", () => {
    const keys = [...digits, key("menu", "hid:7:101")];
    const b = initialBindings(keys, { bindings: { "1": "menu", mode: "gone" } });
    expect(b["1"]).toBe("menu");
    expect(b.mode).toBeUndefined();
    expect(Object.values(b).filter((id) => id === "n1")).toHaveLength(0);
  });

  it("shares bindings with every nine_key action and leaves roles alone", () => {
    const a = { ...key("a", "hid:12:233"), action: { kind: "nine_key", spec: {} } } as ButtonData;
    const b = key("b", "hid:7:30", "1");
    const out = shareBindings([a, b], { "1": "a" });
    expect((out[0].action.spec as { bindings: unknown }).bindings).toEqual({ "1": "a" });
    expect(out[1].role).toBe("1");
    expect(out[1].action.kind).toBe("none");
  });

  it("explains how many keys are still missing", () => {
    expect(nineKeyStatus(digits.slice(0, 5), undefined)).toContain("只学了 5 个键");
  });
});
