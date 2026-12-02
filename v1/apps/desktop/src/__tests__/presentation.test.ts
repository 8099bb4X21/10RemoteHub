import { describe, expect, it } from "vitest";
import {
  buildPalette,
  canRepeatSingleAction,
  importWarnings,
  platformUnsupported,
  pruneMouseShadowedOverrides,
  toggleLosesVoiceStart,
} from "../presentation";
import type { ButtonData, CommonActionEntry, ProfileData, RemoteLibraryData } from "../types";

const commons: CommonActionEntry[] = [
  "next_window",
  "previous_window",
  "focus_next_window",
  "focus_toolbar",
  "focus_floating",
  "snap_left",
  "lock_screen",
].map((target) => ({ target, name: target }));

const ids = (platform: string) =>
  buildPalette(commons, platform, "single").flatMap((g) => g.items.map((i) => i.id));

const button = (id: string, patch: Partial<ButtonData> = {}): ButtonData => ({
  id,
  name: id,
  trigger: `hid:7:${id.length}`,
  rect: [0, 0, 0.1, 0.1],
  action: { kind: "none" },
  double_action: { kind: "none" },
  long_action: { kind: "none" },
  ...patch,
});

const profile = (buttons: ButtonData[], overrides: ProfileData["app_layers"][number]["overrides"]): ProfileData => ({
  id: "p",
  name: "p",
  vendor: 0,
  product: 0,
  version: 1,
  buttons,
  app_layers: [{ id: "l", app_id: "com.example.app", name: "示例", enabled: true, overrides }],
});

describe("home palette", () => {
  it("brings back v0.3.1 advanced navigation on macOS only", () => {
    expect(ids("darwin")).toEqual(
      expect.arrayContaining(["common:focus_next_window", "common:focus_toolbar", "common:focus_floating"])
    );
    expect(ids("windows")).not.toContain("common:focus_toolbar");
  });

  it("offers the native lock action without learning Win+L", () => {
    expect(ids("windows")).toContain("common:lock_screen");
    expect(ids("darwin")).toContain("common:lock_screen");
  });

  it("offers same-app window cycling only where it runs (v0.3.1 MAC_ONLY_ACTIONS)", () => {
    expect(ids("darwin")).toContain("common:next_window");
    expect(ids("windows")).not.toContain("common:next_window");
    expect(ids("windows")).not.toContain("common:previous_window");
    expect(ids("windows")).toContain("common:snap_left");
  });
});

describe("long-press repeat", () => {
  it("only repeats operations that are safe to fire over and over", () => {
    expect(canRepeatSingleAction({ kind: "common", target: "volume_up" })).toBe(true);
    expect(canRepeatSingleAction({ kind: "common", target: "lock_screen" })).toBe(false);
    expect(canRepeatSingleAction({ kind: "common", target: "screenshot" })).toBe(false);
    expect(canRepeatSingleAction({ kind: "shortcut", keys: ["a"] })).toBe(true);
  });
});

describe("imported configs", () => {
  it("names actions the current system cannot run, including nested ones", () => {
    expect(platformUnsupported({ kind: "mac_shortcut", target: "x" }, "windows")).toContain("macOS");
    expect(platformUnsupported({ kind: "mac_shortcut", target: "x" }, "darwin")).toBeNull();
    expect(platformUnsupported({ kind: "common", target: "snap_left" }, "darwin")).toContain("Windows");
    expect(platformUnsupported({ kind: "common", target: "dock" }, "windows")).toBeNull();
    expect(
      platformUnsupported(
        { kind: "macro", steps: [{ action: { kind: "common", target: "space_left" }, delay_ms: 0 }] },
        "windows"
      )
    ).toContain("动作链");
  });

  it("drops app-layer double/long overrides a mouse key would swallow", () => {
    const p = profile([button("m", { action: { kind: "mouse", target: "left" } })], {
      m: { double: { kind: "common", target: "copy" } },
    });
    const { profile: cleaned, pruned } = pruneMouseShadowedOverrides(p);
    expect(pruned).toBe(1);
    expect(cleaned.app_layers[0].overrides).toEqual({});

    const keep = profile([button("m", { action: { kind: "mouse", target: "left" } })], {
      m: { single: { kind: "common", target: "paste" }, double: { kind: "common", target: "copy" } },
    });
    expect(pruneMouseShadowedOverrides(keep).pruned).toBe(0);
  });

  it("counts what the editor would not have let you save", () => {
    const lib: RemoteLibraryData = {
      version: 2,
      active: "r",
      remotes: [
        {
          id: "r",
          name: "r",
          connections: [],
          voice: {} as RemoteLibraryData["remotes"][number]["voice"],
          active_profile_id: "p",
          profiles: [
            profile(
              [
                button("m", { action: { kind: "mouse", target: "left" } }),
                button("s", { action: { kind: "mac_shortcut", target: "x" } }),
                button("n", { action: { kind: "nine_key", spec: { bindings: { "2": "s" } } } }),
              ],
              { m: { long: { kind: "common", target: "copy" } } }
            ),
          ],
        },
      ],
    };
    expect(importWarnings(lib, "windows")).toEqual({ unsupported: 1, mouseShadowed: 1, nineKeyIncomplete: 1 });
    expect(importWarnings(lib, "darwin").unsupported).toBe(0);
  });
});

describe("toggleLosesVoiceStart", () => {
  const voice = (record_mode: "hold" | "toggle", mic_source = "remote") =>
    ({ record_mode, mic_source }) as never;
  it("warns only for an ATV Voice remote's own mic in toggle mode", () => {
    expect(toggleLosesVoiceStart({ voice_protocol: "atv_voice", voice: voice("toggle") })).toBe(true);
    expect(toggleLosesVoiceStart({ voice_protocol: "atv_voice", voice: voice("hold") })).toBe(false);
    expect(toggleLosesVoiceStart({ voice_protocol: "atv_voice", voice: voice("toggle", "computer") })).toBe(false);
    expect(toggleLosesVoiceStart({ voice_protocol: "hid_msbc", voice: voice("toggle") })).toBe(false);
    expect(toggleLosesVoiceStart({ voice_protocol: null, voice: voice("toggle") })).toBe(false);
  });
});
