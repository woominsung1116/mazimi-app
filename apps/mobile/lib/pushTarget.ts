/** Where a tapped notification leads (server: crates/worker expo_push.rs `ExpoPushMessage::new`). Pure. */
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
export const uuidOf = (value: unknown): string | null => typeof value === "string" && UUID.test(value) ? value : null;

/** null: only open the app. An older server sends no type without a programme. */
export function pushTarget(data: Record<string, unknown> | null | undefined): string | null {
  const program = uuidOf(data?.programId), conversation = uuidOf(data?.conversationId);
  if (program) return `/programs/${program}`;
  switch (data?.type) {
    // An answer or an approval card waits in this conversation.
    case "run_done": return conversation ? `/agent?conversationId=${conversation}` : "/agent";
    case "weekly_briefing": return "/agent";
    // Several saved programmes changed.
    case "change_impact": return "/manage";
    default: return null;
  }
}
