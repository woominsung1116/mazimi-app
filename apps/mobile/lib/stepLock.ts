// One tap, one step. A second quick tap on 다음 lands either on the same screen
// (its push has not mounted yet) or on the next one, whose button is at the same place.

/** A step ignores taps this long after it is mounted: the native push (about 350 ms) is still running. */
const SETTLE_MS = 500;
/** And this long after its own tap; then it works again (back, or a save that failed). */
const LEAVE_MS = 1000;

/** Whether a tap at `now` may move on. Made when the step mounts. */
export function createStepLock(mountedAt: number) {
  let left = -Infinity;
  return (now: number): boolean => {
    if (now - mountedAt < SETTLE_MS || now - left < LEAVE_MS) return false;
    left = now;
    return true;
  };
}
