import { describe, expect, it } from "vitest";
import {
  ACTION_KIND_LABELS,
  COMPATIBILITY_COPY,
  NAV_TABS,
  ONBOARDING_COPY,
  PAGE_HEADERS,
  SETTINGS_COPY,
  STATUS_COPY,
  VOICE_ALIGNMENT_COPY,
  VOICE_SOURCE_OPTIONS,
} from "../copy";

const BANNED_JARGON = [
  "WinUSB",
  "VID:PID",
  "0416:0602",
  "HOGP",
  "GATT",
  "UIPI",
  "Interface 3",
  "Interface 4",
  "Raw Input",
  "G.722.1",
  "FIBER0D",
  "Zadig",
  "pnputil",
  "DeviceInterfaceGUIDs",
];

const BANNED_BRANDS = [
  "\u4e2d\u56fd\u79fb\u52a8",
  "\u9b54\u767e\u76d2",
  "\u54aa\u5495",
  "\u7eff\u8054",
  "u" + "green",
];

describe("v1.0 zero-jargon and zero-brand-name UI copy contract", () => {
  const allCopyText = JSON.stringify({
    NAV_TABS,
    PAGE_HEADERS,
    COMPATIBILITY_COPY,
    STATUS_COPY,
    VOICE_SOURCE_OPTIONS,
    VOICE_ALIGNMENT_COPY,
    ONBOARDING_COPY,
    ACTION_KIND_LABELS,
    SETTINGS_COPY,
  });

  it("contains zero low-level jargon in primary user screens", () => {
    for (const term of BANNED_JARGON) {
      expect(allCopyText.toLowerCase()).not.toContain(term.toLowerCase());
    }
  });

  it("contains zero hardware vendor or product brand names", () => {
    for (const brand of BANNED_BRANDS) {
      expect(allCopyText.toLowerCase()).not.toContain(brand.toLowerCase());
    }
  });

  it("provides plain-language two-choice microphone names", () => {
    expect(VOICE_SOURCE_OPTIONS.map((o) => o.title)).toEqual([
      "用电脑麦克风",
      "用遥控器麦克风",
    ]);
  });
});
