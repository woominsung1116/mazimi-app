import type { EventSource } from "./analytics";
import { safeOfficialUrl } from "./assistantTypes";
import { openExternal } from "./openExternalUrl";

/**
 * An approved official external information page (금융 콘텐츠 운영 E안), as the server sends it
 * (`mazimi_core::external_info::ExternalInfo`): the 비서's external card and a saved row that is no
 * longer provided. Not a benefit: no eligibility, save, application or alert.
 */
export interface ExternalInfo {
  key: string;
  category_label: string;
  title: string;
  description: string;
  institution: string;
  button_label: string;
  /** The 비서 card's button; a server without it sends only `button_label`. */
  assistant_button?: string;
  url: string;
}

/** 금융감독원 금융상품 한눈에, the home banner's page: its general entry, never with the user's profile
 *  or search terms. The server's allowlist holds the same URL (crates/core/src/external_info.rs). */
export const FSS_FINLIFE_URL = "https://finlife.fss.or.kr/";

/** Opens an official page after the client's own URL check, counted as one outbound_click from `source`
 *  (never with a programme id: the page is no benefit); false when it did not open. */
export async function openOfficialInfo(url: string, source: EventSource): Promise<boolean> {
  const safe = safeOfficialUrl(url);
  if (!safe) return false;
  try {
    await openExternal(safe, { source, linkKind: "official" });
    return true;
  } catch {
    return false;
  }
}
