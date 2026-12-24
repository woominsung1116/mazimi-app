// One tap, one step. A second quick tap on 다음 lands either on the same screen
// (the next one is not shown yet) or on the next one, whose button is at the same place.

/** A step ignores taps this long after it is shown: the native push (about 350 ms) is still running. */
const SETTLE_MS = 500;
/** And this long after its own tap; then it works again (back, or a save that failed). */
const LEAVE_MS = 1000;

/** `arrive`: the step came into view. Not when it was mounted: the stack can keep a step and show it again.
 * `tap`: whether a tap may move on. */
export function createStepLock() {
  let shown = -Infinity;
  let left = -Infinity;
  return {
    arrive(now: number): void { shown = now; },
    tap(now: number): boolean {
      if (now - shown < SETTLE_MS || now - left < LEAVE_MS) return false;
      left = now;
      return true;
    },
  };
}
