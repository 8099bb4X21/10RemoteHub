// Ordering and pacing of learn-mode traffic between the add dialog and the runtime.

/**
 * A learned key's release that follows its press this closely waits until the press has been
 * shown. The dialog keeps one key event at a time, and keys recovered by the 补键组件 arrive as a
 * press and a release within a millisecond: without the wait the photo step only ever saw the
 * release and learned nothing (2026-11-27, `18D1:9450`).
 */
export const LEARNED_PRESS_MIN_MS = 150;

/** How long to hold back a release whose press arrived at `downAt` (0 = deliver now). */
export function releaseDelayMs(downAt: number | undefined, now: number): number {
  if (downAt === undefined) return 0;
  return Math.max(0, LEARNED_PRESS_MIN_MS - (now - downAt));
}

/**
 * Runs async calls one after another in the order they were made. Each `set_learn_mode` runs on
 * its own runtime thread, so an effect's cleanup (off) and the next effect (on) sent together could
 * land in either order and leave learn mode off, or flip the Bluetooth link between remotes.
 */
export function serialized<A extends unknown[]>(
  call: (...args: A) => Promise<void>
): (...args: A) => Promise<void> {
  let tail: Promise<void> = Promise.resolve();
  return (...args: A) => {
    const next = tail.then(() => call(...args)).catch(() => undefined);
    tail = next;
    return next;
  };
}
