import { describe, expect, it } from "vitest";
import { LEARNED_PRESS_MIN_MS, releaseDelayMs, serialized } from "../learnPacing";

describe("releaseDelayMs", () => {
  it("holds back a release that comes right after its press", () => {
    expect(releaseDelayMs(1_000, 1_000)).toBe(LEARNED_PRESS_MIN_MS);
    expect(releaseDelayMs(1_000, 1_100)).toBe(LEARNED_PRESS_MIN_MS - 100);
  });

  it("delivers a normal release, or one without a known press, at once", () => {
    expect(releaseDelayMs(1_000, 1_000 + LEARNED_PRESS_MIN_MS)).toBe(0);
    expect(releaseDelayMs(1_000, 5_000)).toBe(0);
    expect(releaseDelayMs(undefined, 5_000)).toBe(0);
  });
});

describe("serialized", () => {
  it("finishes calls in the order they were made, even when an earlier one is slower", async () => {
    const done: string[] = [];
    const call = serialized(async (name: string, ms: number) => {
      await new Promise((r) => setTimeout(r, ms));
      done.push(name);
    });
    // An effect cleanup (off, slow) and the next effect (on, fast) sent in the same tick.
    await Promise.all([call("off", 30), call("on", 0)]);
    expect(done).toEqual(["off", "on"]);
  });

  it("keeps going after a failed call", async () => {
    const done: string[] = [];
    const call = serialized(async (name: string) => {
      if (name === "bad") throw new Error("boom");
      done.push(name);
    });
    await Promise.all([call("bad"), call("good")]);
    expect(done).toEqual(["good"]);
  });
});
