/** How many onboarding screens lie on top of the stack; 0 when no other screen is below them.
 * Not always five: a refused save sends the person back to an earlier step, and the steps after it open again. */
export function openSteps(routes: readonly { name: string }[] = []): number {
  let below = routes.length;
  while (below && routes[below - 1].name.startsWith("onboarding/")) below--;
  return below ? routes.length - below : 0;
}
