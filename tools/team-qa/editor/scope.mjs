// Only these tracked mobile screen files can be proposed, tested and published.
const home = "app/(tabs)/index.tsx",
  explore = "app/(tabs)/explore.tsx",
  program = "app/programs/[id].tsx";
const discovery = "components/Discovery.tsx",
  common = "components/FigmaUI.tsx";
const survey = ["components/QuickSurvey.tsx", home, common];
export const scope = {
  start: [home, common, "components/RecommendationCard.tsx"],
  search: [explore, discovery, common],
  related: [explore, discovery, common],
  local: [explore, discovery, "components/DistrictPicker.tsx", "components/RegionField.tsx"],
  detail: ["components/ConditionOptions.tsx", "app/similar-benefits.tsx", program],
  brand: ["components/BrandFavorite.tsx", "app/brand-benefits.tsx", program],
  guest: [
    "components/LoginPromptDialog.tsx",
    "components/NonMemberState.tsx",
    "components/BrandFavorite.tsx",
    program,
  ],
  survey,
  branch: survey,
  popup: survey,
  assistant: [
    "components/GoalChoice.tsx",
    "app/(tabs)/agent.tsx",
    "components/AgentCards.tsx",
    "components/AssistantUI.tsx",
  ],
};
export function validFiles(key, files) {
  return (
    Object.hasOwn(scope, key) &&
    Array.isArray(files) &&
    files.length >= 1 &&
    files.length <= 3 &&
    new Set(files.map((f) => f?.path)).size === files.length &&
    files.every(
      (f) =>
        f &&
        scope[key].includes(f.path) &&
        typeof f.content === "string" &&
        f.content.length > 0 &&
        Buffer.byteLength(f.content) < 180000 &&
        !f.content.includes("\0"),
    )
  );
}
