import type { SurveyChange } from "@/lib/api";
import { teamConfig, teamRequest, teamSite } from "./team";

// Queue only presentation data after a successful admin mutation. The design
// file never gets the internal name, audience, program IDs or responses.
export async function enqueueDesign(change: SurveyChange, saved: { id: string; revision: number }) {
  if (process.env.MAZIMI_TEAM_SITE !== teamSite) return "off";
  try {
    const { id, revision } = saved;
    const design =
      "payload" in change
        ? {
            id,
            revision,
            state: change.action === "draft" ? "draft" : "published",
            surface: change.payload.interest ? "interest" : "home",
            title: change.payload.title,
            caption: change.payload.caption,
            art: change.payload.art,
            questions: change.payload.questions.map((q) => ({ text: q.text, options: q.options, next: q.next })),
          }
        : { id, revision, state: change.action === "end" ? "ended" : "discarded" };
    const response = await teamRequest(
      await teamConfig(),
      "/internal/figma/campaign",
      "campaign",
      Buffer.from(JSON.stringify(design)),
      AbortSignal.timeout(2800),
      true,
    );
    return response.status === 200 ? JSON.parse(response.data.toString()).status : "unavailable";
  } catch {
    return "unavailable";
  }
}
