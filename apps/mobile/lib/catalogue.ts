import { keepPreviousData, useQueries, useQuery } from "@tanstack/react-query";
import { api, ApiRequestError, type ProfileInput } from "./api";
import { useAuthStore } from "@/store/auth";
import type { ConditionStatus } from "./verifiedSections";

/**
 * Whether the server serves the provider/field axes (provider_category on list
 * items). undefined until known; false on an older server or a failed probe,
 * so tabs fall back to the legacy program_type filter instead of an unfiltered list.
 */
export function useCategorySupport(): boolean | undefined {
  const probe = useQuery({
    queryKey: ["programs-capability"],
    queryFn: async () => { const page = await api.getPrograms({ per_page: 1 }); return page.items.length === 0 || "provider_category" in page.items[0]; },
    staleTime: 30 * 60_000, retry: 1,
  });
  if (probe.isError) return false;
  return probe.data;
}

/**
 * Whether 직접 추가 (document-items) exists on this server. Probed once per app
 * session for guests and members alike; undefined until known and false on a
 * failed probe, so the feature stays hidden instead of offering a login that
 * leads to nothing (M4).
 */
export function useDocumentItemsSupport(): boolean | undefined {
  const probe = useQuery({ queryKey: ["document-items-capability"], queryFn: api.hasDocumentItemsRoute, staleTime: Infinity, gcTime: Infinity, retry: 1 });
  if (probe.isError) return false;
  return probe.data;
}

/**
 * A member's recommendations (GET /api/v1/recommendations, the saved profile).
 * Every screen shares the ["recommend", …] prefix, so one invalidation refreshes them all;
 * `limit` asks for the first N items only (홈), and is part of the key.
 * Guests have no profile, so no request is made (feedback F7.1).
 */
export function useRecommendations(profile: ProfileInput | null, limit?: number) {
  const user = useAuthStore(s => s.user);
  return useQuery({
    queryKey: ["recommend", profile, user?.id, limit ?? "all"],
    queryFn: () => api.getRecommendations(profile!, "youth", limit),
    enabled: !!profile && !!user,
    // 409 profile_required: the saved conditions are incomplete. Retrying will not help.
    retry: (count, error) => !(error instanceof ApiRequestError && (error.status === 409 || error.status === 401)) && count < 2,
  });
}

/** At most this many ids per status request (the server's bound). */
const STATUS_BATCH = 100;

/** One row's status as the full list decides it; `verified`: listed 조건 확인됨. */
export interface ConditionStatusEntry {
  condition_status: ConditionStatus;
  verified: boolean;
}

/**
 * The card status of the listed rows for a member's saved profile
 * (GET /api/v1/recommendations/status), as the full list decides it: a row the
 * list hides still has its failed status here. One query per 100 ids in the
 * order they appear, so a new page reads only its own chunk. Guests and servers
 * without the route get undefined, so cards keep their own default.
 */
export function useConditionStatuses(profile: ProfileInput | null, ids: readonly string[]) {
  const user = useAuthStore(s => s.user);
  const unique = [...new Set(ids)];
  const chunks: string[][] = [];
  for (let i = 0; i < unique.length; i += STATUS_BATCH) chunks.push(unique.slice(i, i + STATUS_BATCH));
  const results = useQueries({
    queries: chunks.map(chunk => ({
      queryKey: ["recommend", "status", profile, user?.id, chunk],
      queryFn: () => api.getConditionStatuses(chunk),
      enabled: !!profile && !!user,
      placeholderData: keepPreviousData,
      retry: (count: number, error: Error) => !(error instanceof ApiRequestError && [401, 404, 405, 409].includes(error.status)) && count < 2,
    })),
  });
  const loaded = results.flatMap(result => (result.data ? [result.data] : []));
  if (!loaded.length) return undefined;
  const statuses = new Map<string, ConditionStatusEntry>();
  for (const page of loaded) for (const item of page.items) statuses.set(item.program_id, { condition_status: item.condition_status, verified: item.verified === true });
  return { statuses, sectionEnabled: loaded.some(page => page.verified_section_enabled === true) };
}
