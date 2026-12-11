// Which application the 이어 신청 팝업 offers. Dates are KST calendar days.
import type { ApplicationDetail } from "./api";
import { daysLeft, kstDay } from "./deadline";

/** An application untouched for more days than this no longer counts as paused. */
export const RESUME_MAX_IDLE_DAYS = 30;

/**
 * The most recently updated application still in progress (`inProgress`), not withheld, not dismissed,
 * updated within `RESUME_MAX_IDLE_DAYS` and not past its deadline (the deadline day itself still counts).
 * Without a deadline (상시 모집) only the idle rule applies.
 */
export function resumeTarget(
  items: readonly ApplicationDetail[],
  inProgress: (item: ApplicationDetail) => boolean,
  dismissed: readonly string[],
  now = Date.now(),
): ApplicationDetail | undefined {
  const today = kstDay(now);
  return items
    .filter(item => inProgress(item) && !item.withheld && !dismissed.includes(item.program_id)
      && today - kstDay(Date.parse(item.updated_at)) <= RESUME_MAX_IDLE_DAYS
      && !(item.deadline && daysLeft(item.deadline, now) < 0))
    .sort((a, b) => Date.parse(b.updated_at) - Date.parse(a.updated_at))[0];
}
