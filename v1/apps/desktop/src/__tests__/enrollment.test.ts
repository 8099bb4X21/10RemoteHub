import { describe, expect, it } from "vitest";
import {
  PROBE_MISSING_RELEASE_MS,
  PROBE_NO_SIGNAL_MS,
  aiRequest,
  remoteKindOf,
  remoteKindText,
  classify,
  deviceAccess,
  deviceMicLevel,
  probeOnKey,
  probeOnTick,
  probeStart,
  unlistedAccessText,
} from "../enrollment";
import type { DetectedDevice } from "../types";

const dev = (over: Partial<DetectedDevice> = {}): DetectedDevice => ({
  id: "usb:620a:0407",
  name: "遥控器",
  transport: "蓝牙",
  vendor: 0x620a,
  product: 0x0407,
  exclusive_ready: false,
  needs_takeover: false,
  ...over,
});

describe("「试按一次」probe", () => {
  it("confirms only after a press and its release", () => {
    let s = probeStart();
    s = probeOnKey(s, { trigger: "hid:7:82", down: true }, 0);
    expect(s.step).toBe("down_only");
    s = probeOnKey(s, { trigger: "hid:7:82", down: false }, 100);
    expect(s.step).toBe("confirmed");
    expect(s.confirmed).toBe("hid:7:82");
  });

  it("flags a second distinct key as multiple signals", () => {
    let s = probeStart();
    s = probeOnKey(s, { trigger: "hid:7:62", down: true }, 0);
    s = probeOnKey(s, { trigger: "hid:12:207", down: true }, 5);
    expect(s.step).toBe("multiple_keys");
  });

  it("times out to missing release and to no signal", () => {
    let s = probeOnKey(probeStart(), { trigger: "hid:7:40", down: true }, 1000);
    s = probeOnTick(s, 0, 1000 + PROBE_MISSING_RELEASE_MS);
    expect(s.step).toBe("missing_release");
    expect(probeOnTick(probeStart(), 0, PROBE_NO_SIGNAL_MS).step).toBe("no_signal");
  });

  it("ignores a stray release and reports an already-bound key", () => {
    let s = probeOnKey(probeStart(), { trigger: "hid:7:40", down: false }, 0);
    expect(s.step).toBe("waiting");
    s = probeOnKey(s, { trigger: "hid:7:40", down: true }, 1);
    s = probeOnKey(s, { trigger: "hid:7:40", down: false }, 2, new Set(["hid:7:40"]));
    expect(s.step).toBe("duplicate_key");
  });
});

describe("access verdicts and boundaries", () => {
  it("describes readable devices in plain language", () => {
    expect(deviceAccess(dev({ vendor: 0x0416, product: 0x0602, transport: "USB" })).text).toContain(
      "配套接收器 0416:0602"
    );
    expect(deviceAccess(dev()).level).toBe("direct");
    expect(deviceAccess(dev({ needs_takeover: true })).level).toBe("one_click");
    expect(deviceMicLevel(dev({ voice_protocol: "usb-0416-0602" }))).toBe("direct");
    expect(deviceMicLevel(dev({ vendor: 0x0416, product: 0x0300 }))).toBe("dongle");
    expect(deviceMicLevel(dev())).toBe("none");
  });

  it("classifies unlisted devices like v0.3.1", () => {
    expect(classify({ collections: [[0xff00, 1]], pages: [] })).toBe("vendor_page");
    expect(classify({ collections: [[1, 0x80]], pages: [1] })).toBe("system_control");
    expect(classify({ collections: [[1, 5]], pages: [9] })).toBe("gamepad_buttons");
    expect(classify({ collections: [[1, 2]], pages: [1] })).toBe("");
    expect(unlistedAccessText("vendor_page", { platform: "darwin" })).toContain("厂商私有报告");
  });

  it("sorts remotes into the four kinds, tested remotes by ID", () => {
    expect(remoteKindOf({ transport: "USB", vendor: 0x0416, product: 0x0602 })).toBe("receiver");
    expect(remoteKindOf({ transport: "蓝牙", vendor: 0x620a, product: 0x0407 })).toBe("standard_bt");
    expect(remoteKindOf({ transport: "蓝牙", vendor: 0x18d1, product: 0x9450 })).toBe("partial_bt");
    expect(remoteKindOf({ transport: "蓝牙", vendor: 0x0416, product: 0x0300 })).toBe("dongle_bt");
    expect(remoteKindOf({ transport: "蓝牙", vendor: 0x2717, product: 0x32b8 })).toBe("dongle_bt");
    // Unknown remotes: by how they reached the computer.
    expect(remoteKindOf({ transport: "USB", vendor: 0x1234, product: 0x0001 })).toBe("receiver");
    expect(remoteKindOf({ transport: "Bluetooth", vendor: 0x1234, product: 0x0002 })).toBe("standard_bt");
    expect(remoteKindOf({ transport: "Bluetooth", vendor: 0x1234, product: 0x0002 }, { keysDropped: true })).toBe(
      "partial_bt"
    );
    expect(remoteKindOf({ transport: "ble", vendor: 0x1234, product: 0x0003, id: "ble:aa" })).toBe("dongle_bt");
    expect(
      remoteKindOf({ transport: "蓝牙", vendor: 0x1234, product: 0x0004, rejected_by_system: true })
    ).toBe("dongle_bt");
    expect(remoteKindText("partial_bt")).toBe(
      "这只遥控器属于第 3 类「系统读不全的蓝牙遥控器」（同类：谷歌遥控器 18D1:9450）。"
    );
    expect(deviceMicLevel(dev({ transport: "蓝牙", vendor: 0x2717, product: 0x32b8 }))).toBe("dongle");
  });

  it("builds an AI request with boundary facts but no serials", () => {
    const text = aiRequest({
      version: "1.0.0-alpha.57",
      step: "no_signal",
      kase: "vendor_page",
      kind: "receiver",
      device: { transport: "USB", vendor: 0x1234, product: 0xabcd, collections: [[0xff00, 1]] },
      diagnostics: "{}",
    });
    expect(text).toContain("卡在哪一步：选中了设备，按键没有任何信号");
    expect(text).toContain("设备：USB 1234:ABCD");
    expect(text).toContain("遥控器类型：第 1 类「2.4G 接收器遥控器」");
    expect(text).toContain("初步判断：厂商私有报告");
    expect(text).toContain("App 生成的脱敏接入诊断");
  });
});
