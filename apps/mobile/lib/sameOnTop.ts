type Route = { name: string; params?: object; state?: State };
type State = { index?: number; routes: readonly Route[] };

const idOf = (name: string, params?: object) => name.replace(/\[(\w+)\]/g, (_, key: string) => String((params as Record<string, unknown> | undefined)?.[key]));

/** For a stack screen's `dangerouslySingular`: its id while the same screen is on top, so that a second quick tap
 * opens no second one. Else none. With a fixed id a screen lower in the stack is pulled out and put on top;
 * iOS then stops answering touches, often only after the next 뒤로, until the app is closed. */
export function sameOnTop(root: State | undefined, name: string, params?: object): string | undefined {
  for (let state = root; state;) {
    const route: Route | undefined = state.routes[state.index ?? state.routes.length - 1];
    if (route?.name === name) return idOf(name, route.params) === idOf(name, params) ? idOf(name, params) : undefined;
    state = route?.state;
  }
  return undefined;
}
